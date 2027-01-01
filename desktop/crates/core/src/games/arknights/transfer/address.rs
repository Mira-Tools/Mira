//! The address and the code AMR shows, as a user types or pastes them.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::prelude::*;

/// The port AMR takes when it is free.
const PORT: u16 = 38311;
/// Letters and digits that are not mistaken for one another.
const LETTERS: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_LENGTH: usize = 8;

/// Of the same network, by address: nothing that is reached over the internet.
pub(super) fn is_local(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => address.is_private() || address.is_link_local() || address.is_loopback(),
        IpAddr::V6(address) => {
            address.is_loopback() || address.is_unicast_link_local() || address.is_unique_local()
        }
    }
}

/// What a Chinese input method writes instead of letters, digits and signs of an address.
fn plain(text: &str) -> String {
    let narrow = |letter: char| match letter {
        '。' => '.',
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(letter as u32 - 0xfee0).unwrap_or(letter),
        letter => letter,
    };
    text.trim().chars().map(narrow).collect()
}

/// The code without the spaces and dashes it was typed with. Nothing while it is not complete.
pub fn code(text: &str) -> Option<String> {
    let code: String = plain(text).to_uppercase().chars().filter(char::is_ascii_alphanumeric).collect();
    (code.len() == CODE_LENGTH && code.chars().all(|letter| LETTERS.contains(letter))).then_some(code)
}

/// An address such as `192.168.1.5:38311` or `http://192.168.1.5:38311/#ABCD2345`, with the code
/// when the text has one.
pub fn parse(text: &str) -> Result<(SocketAddr, Option<String>)> {
    let text = plain(text);
    let (place, key) = text.split_once('#').map_or((text.as_str(), None), |(place, key)| (place, Some(key)));
    let place = place.split_once("://").map_or(place, |(_, place)| place).trim().trim_end_matches('/');
    let socket = |ip: IpAddr| SocketAddr::new(ip, PORT);
    let alone = || place.parse::<Ipv4Addr>().map(IpAddr::from).or_else(|_| {
        place.trim_start_matches('[').trim_end_matches(']').parse::<Ipv6Addr>().map(IpAddr::from)
    });
    let address = place.parse::<SocketAddr>().ok().or_else(|| alone().ok().map(socket));
    let address = address.filter(|address| address.port() != 0);
    let address = address.with_context(|| t!("desktop.ark.transfer.errors.address"))?;
    ensure!(is_local(address.ip()), t!("desktop.ark.transfer.errors.notLocal"));
    Ok((address, key.and_then(code)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_understood_the_way_it_is_typed_or_pasted() {
        let read = |text: &str| parse(text).map(|(address, code)| (address.to_string(), code));
        let expected = "192.168.1.5:38311".to_owned();
        for text in ["192.168.1.5:38311", " http://192.168.1.5:38311/ ", "192.168.1.5", "192。168。1。5：38311"] {
            assert_eq!(read(text).unwrap(), (expected.clone(), None), "{text}");
        }
        let linked = read("http://192.168.1.5:40001/#ABCD2345").unwrap();
        assert_eq!(linked, ("192.168.1.5:40001".to_owned(), Some("ABCD2345".to_owned())));
        assert_eq!(read("[fe80::1]:38311").unwrap().0, "[fe80::1]:38311");
        assert_eq!(read("127.0.0.1").unwrap().0, "127.0.0.1:38311");
        for refused in ["", "phone", "192.168.1", "8.8.8.8:38311", "http://example.org/#ABCD2345", "192.168.1.5:0", "[2001:db8::1]:38311"] {
            assert!(read(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn a_code_is_read_without_its_spaces_and_dashes() {
        for text in ["ABCD2345", "abcd 2345", "abcd-2345", " ＡＢＣＤ２３４５ "] {
            assert_eq!(code(text).as_deref(), Some("ABCD2345"), "{text}");
        }
        // 0, 1, I and O are not among the letters.
        for text in ["ABCD234", "ABCD23456", "ABCD2340", "ABCDI345", ""] {
            assert_eq!(code(text), None, "{text}");
        }
    }
}
