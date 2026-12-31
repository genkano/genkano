//! Les demandes qui changent le réseau Matter.

use genkano_link::Request;

/// La place prévue par Matter pour un nom, en octets.
const NAME_MAX: usize = 32;

/// Un ajout cherche l'appareil sur le réseau, puis échange des certificats.
pub(crate) fn delay_ms(request: &Request) -> u64 {
    match request {
        Request::Add(_) => 180_000,
        Request::Open(_) | Request::Pair { .. } | Request::Rename { .. } | Request::Link { .. } => 10_000,
        Request::Remove { .. } => 60_000,
    }
}

pub(crate) fn valid_name(name: &str) -> bool {
    let name = name.trim();
    (1..=NAME_MAX).contains(&name.len()) && !name.contains(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fit_in_the_device() {
        assert!(valid_name(" Lampe du salon "));
        for name in ["", "  ", "a\nb", "é".repeat(17).as_str()] {
            assert!(!valid_name(name), "{name}");
        }
    }
}
