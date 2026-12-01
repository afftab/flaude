//! Desktop notifications and the Dock badge (SPEC §7.3.2, §7.7).
//!
//! `UNUserNotificationCenter` only works for an app bundle, so when Flaude runs unbundled
//! (`cargo run`) notifications are skipped and logged instead of crashing. Permission is
//! requested lazily, the first time a notification is needed. One notification per tab: a new
//! one replaces the previous (identifier = the tab id), and activating the tab clears it.
//!
//! The rule that decides whether to post at all is the pure [`should_notify`]: a notification
//! is worth posting unless the user is already looking at that tab, i.e. unless the app is
//! frontmost **and** the tab is the active one (SPEC §7.3.2, §7.7.2).

use crate::config::Notifications;
use crate::tabs::TabId;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::NSApplication;
use objc2_foundation::*;
use objc2_user_notifications::*;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;

/// True when running from an `.app` bundle (notifications need one).
fn is_bundled() -> bool {
    let bundle = NSBundle::mainBundle();
    bundle.bundleIdentifier().is_some() && bundle.bundlePath().to_string().ends_with(".app")
}

/// Why a notification is being considered (SPEC §7.7.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationKind {
    /// An agent hook says the tab needs the user's input.
    NeedsInput,
    /// An agent hook says the tab finished its turn.
    Finished,
    /// The terminal itself asked for one (OSC 9 / OSC 777, SPEC §7.3.2).
    Desktop,
}

/// The notification rule of SPEC §7.3.2 and §7.7.2, as one pure decision: post when the app
/// is not frontmost **or** the tab is inactive, never when the user is already looking at
/// the tab, and never while `notifications.enabled` is off. `kind` is `None` for a phase
/// change that is not worth a notification (the tab went back to `Idle`, say).
///
/// The sound setting (§7.7.5) is applied by the caller to a notification that is posted, and
/// the Dock badge and ⌘J count tabs that need input whether or not a banner was posted, so
/// neither is part of this decision.
pub fn should_notify(
    app_active: bool,
    tab_active: bool,
    kind: Option<NotificationKind>,
    settings: &Notifications,
) -> bool {
    if kind.is_none() || !settings.enabled {
        return false;
    }
    !(app_active && tab_active)
}

define_class!(
    // SAFETY: NSObject subclass without ivars or Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlaudeNotifyDelegate"]
    struct NotifyDelegate;

    unsafe impl NSObjectProtocol for NotifyDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotifyDelegate {
        /// Show banners even while Flaude is frontmost (we only post when it matters).
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            let options =
                UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List;
            completion.call((options,));
        }

        /// Clicking a notification activates the app and selects the tab (SPEC §7.7.3).
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion: &block2::DynBlock<dyn Fn()>,
        ) {
            let identifier = response.notification().request().identifier().to_string();
            crate::controller::activate_from_notification(&identifier);
            completion.call(());
            #[allow(deprecated)] // `activate()` is not available on the macOS versions we target.
            NSApplication::sharedApplication(self.mtm()).activateIgnoringOtherApps(true);
        }
    }
);

impl NotifyDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<NotifyDelegate> {
        let this = mtm.alloc::<NotifyDelegate>().set_ivars(());
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }
}

pub struct Notifier {
    center: Option<Retained<UNUserNotificationCenter>>,
    // Kept alive: the center holds its delegate weakly.
    _delegate: Option<Retained<NotifyDelegate>>,
    asked_for_permission: Cell<bool>,
    /// Tabs with a notification still delivered. A mirror of Notification Center, which no
    /// test can read: `post` adds, `clear` removes (the input driver's `expect-notify-delivered`).
    delivered: RefCell<HashSet<TabId>>,
}

impl Notifier {
    pub fn new(mtm: MainThreadMarker) -> Notifier {
        if !is_bundled() {
            tracing::info!("not running from an app bundle: desktop notifications are disabled");
            return Notifier {
                center: None,
                _delegate: None,
                asked_for_permission: Cell::new(false),
                delivered: RefCell::new(HashSet::new()),
            };
        }
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let delegate = NotifyDelegate::new(mtm);
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        Notifier {
            center: Some(center),
            _delegate: Some(delegate),
            asked_for_permission: Cell::new(false),
            delivered: RefCell::new(HashSet::new()),
        }
    }

    /// Ask for permission the first time a notification is needed.
    fn ensure_permission(&self, center: &UNUserNotificationCenter) {
        if self.asked_for_permission.replace(true) {
            return;
        }
        let options = UNAuthorizationOptions::Alert
            | UNAuthorizationOptions::Sound
            | UNAuthorizationOptions::Badge;
        let handler =
            block2::RcBlock::new(|granted: objc2::runtime::Bool, _error: *mut NSError| {
                tracing::info!("notification permission granted: {}", granted.as_bool());
            });
        center.requestAuthorizationWithOptions_completionHandler(options, &handler);
    }

    /// Post (or replace) the notification for `tab`.
    pub fn post(&self, tab: TabId, title: &str, body: &str, sound: bool) {
        self.delivered.borrow_mut().insert(tab);
        // A driven debug launch must not leave anything in the user's Notification Center
        // (SPEC §11.4): the mirror above still records the delivery, so `expect-notify`
        // and `expect-notify-delivered` keep working.
        #[cfg(debug_assertions)]
        if crate::controller::platform::external_effects_suppressed() {
            tracing::info!("notification suppressed (driven launch): {title} / {body}");
            return;
        }
        let Some(center) = &self.center else {
            tracing::debug!("notification skipped (unbundled): {title} / {body}");
            return;
        };
        self.ensure_permission(center);
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        content.setBody(&NSString::from_str(body));
        if sound {
            content.setSound(Some(&UNNotificationSound::defaultSound()));
        }
        let identifier = NSString::from_str(&tab.to_string());
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &identifier,
            &content,
            None,
        );
        let done = block2::RcBlock::new(|error: *mut NSError| {
            if !error.is_null() {
                tracing::warn!("could not deliver notification");
            }
        });
        center.addNotificationRequest_withCompletionHandler(&request, Some(&done));
    }

    /// Remove a tab's delivered notification (it became active, or was closed).
    pub fn clear(&self, tab: TabId) {
        if !self.delivered.borrow_mut().remove(&tab) {
            return;
        }
        let Some(center) = &self.center else { return };
        let identifier = NSString::from_str(&tab.to_string());
        let identifiers = NSArray::from_slice(&[&*identifier]);
        center.removeDeliveredNotificationsWithIdentifiers(&identifiers);
    }

    /// How many tabs still have a delivered notification (the debug mirror, see `delivered`).
    #[cfg(debug_assertions)]
    pub fn delivered(&self) -> usize {
        self.delivered.borrow().len()
    }
}

/// Dock badge = number of tabs that need input (SPEC §7.7.4). `0` clears it.
pub fn set_dock_badge(mtm: MainThreadMarker, count: usize) {
    let tile = NSApplication::sharedApplication(mtm).dockTile();
    if count == 0 {
        tile.setBadgeLabel(None);
    } else {
        tile.setBadgeLabel(Some(&NSString::from_str(&count.to_string())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(enabled: bool, sound: bool) -> Notifications {
        Notifications { enabled, sound }
    }

    #[test]
    fn the_rule_posts_unless_the_user_is_looking_at_the_tab() {
        let on = settings(true, false);
        // app frontmost + the tab in front: the user sees it happen
        assert!(!should_notify(
            true,
            true,
            Some(NotificationKind::NeedsInput),
            &on
        ));
        // app in the background, the tab is the active one
        assert!(should_notify(
            false,
            true,
            Some(NotificationKind::NeedsInput),
            &on
        ));
        // app frontmost, another tab is in front
        assert!(should_notify(
            true,
            false,
            Some(NotificationKind::Finished),
            &on
        ));
        // neither
        assert!(should_notify(
            false,
            false,
            Some(NotificationKind::Desktop),
            &on
        ));
        // every kind follows the same rule
        for kind in [
            NotificationKind::NeedsInput,
            NotificationKind::Finished,
            NotificationKind::Desktop,
        ] {
            assert!(should_notify(false, true, Some(kind), &on));
            assert!(!should_notify(true, true, Some(kind), &on));
        }
    }

    #[test]
    fn the_setting_can_turn_notifications_off() {
        let off = settings(false, true);
        assert!(!should_notify(
            false,
            false,
            Some(NotificationKind::NeedsInput),
            &off
        ));
    }

    #[test]
    fn a_phase_change_that_is_not_a_notification_is_not_one() {
        assert!(!should_notify(false, false, None, &settings(true, false)));
    }

    #[test]
    fn the_sound_setting_does_not_change_the_decision() {
        // §7.7.5: `sound` only adds the system sound to a posted notification.
        for sound in [false, true] {
            let settings = settings(true, sound);
            assert!(should_notify(
                false,
                true,
                Some(NotificationKind::NeedsInput),
                &settings
            ));
            assert!(!should_notify(
                true,
                true,
                Some(NotificationKind::NeedsInput),
                &settings
            ));
        }
    }
}
