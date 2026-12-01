//! Minimal standard base64 (RFC 4648, with padding) for the wrapped status-line command
//! (SPEC §3.11.3): the user's own command is carried in the `--chain-b64` argument, where
//! it must survive being a shell word.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `data` as base64 with `=` padding.
pub fn encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let bytes = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let packed = (u32::from(bytes[0]) << 16) | (u32::from(bytes[1]) << 8) | u32::from(bytes[2]);
        out.push(symbol(packed, 18));
        out.push(symbol(packed, 12));
        out.push(if chunk.len() > 1 {
            symbol(packed, 6)
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            symbol(packed, 0)
        } else {
            '='
        });
    }
    out
}

fn symbol(packed: u32, shift: u32) -> char {
    ALPHABET[((packed >> shift) & 63) as usize] as char
}

/// Decode standard base64; `None` on any character outside the alphabet before the padding.
/// Padding and whatever follows it are not required.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_length_and_the_vectors() {
        for len in 0..40usize {
            let data: Vec<u8> = (0..len).map(|n| (n * 37 % 256) as u8).collect();
            let text = encode(&data);
            assert_eq!(text.len(), len.div_ceil(3) * 4, "{text}");
            assert_eq!(decode(&text).as_deref(), Some(data.as_slice()), "{text}");
        }
        assert_eq!(encode(b""), "");
        assert_eq!(encode(b"f"), "Zg==");
        assert_eq!(encode(b"fo"), "Zm8=");
        assert_eq!(encode(b"foo"), "Zm9v");
        assert_eq!(encode(b"foo\x00bar"), "Zm9vAGJhcg==");
    }

    #[test]
    fn a_shell_command_survives_as_one_word() {
        let command = "jq -r '\"[\\(.model.display_name)] \\(.context_window.used_percentage // 0)% context\"'";
        let text = encode(command.as_bytes());
        for c in text.chars() {
            assert!(c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '=');
        }
        assert_eq!(
            decode(&text)
                .as_deref()
                .and_then(|bytes| std::str::from_utf8(bytes).ok()),
            Some(command)
        );
    }

    #[test]
    fn invalid_input_is_none() {
        assert_eq!(decode("Zg==").as_deref(), Some(b"f".as_slice()));
        assert_eq!(
            decode("Zm9v!!!!"),
            None,
            "garbage after the data is refused"
        );
        assert_eq!(decode("Z m 9"), None);
        assert_eq!(
            decode("Zm9"),
            Some(vec![b'f', b'o']),
            "missing padding is tolerated"
        );
    }
}
