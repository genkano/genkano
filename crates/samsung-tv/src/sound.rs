//! Le volume, par `UPnP` : la télécommande ne connaît que « plus fort » et
//! « moins fort », sans dire où en est le téléviseur.

use crate::http;

const SERVICE: &str = "urn:schemas-upnp-org:service:RenderingControl:1";
const PAGE: &str = "/dmr";
/// Là où les téléviseurs rangent ce service, s'ils ne le disent pas.
const USUAL: &str = "/upnp/control/RenderingControl1";

/// Une question posée au téléviseur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Où se règle le son.
    Where,
    Volume,
    Mute,
    SetVolume(u8),
    SetMute(bool),
}

impl Ask {
    /// La demande à envoyer, vers l'adresse trouvée par [`place`].
    pub fn written(self, place: Option<&str>) -> Vec<u8> {
        let (action, value) = match self {
            Self::Where => return http::get(PAGE),
            Self::Volume => ("GetVolume", String::new()),
            Self::Mute => ("GetMute", String::new()),
            Self::SetVolume(level) => ("SetVolume", format!("<DesiredVolume>{level}</DesiredVolume>")),
            Self::SetMute(muted) => ("SetMute", format!("<DesiredMute>{}</DesiredMute>", u8::from(muted))),
        };
        let body = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="{SERVICE}"><InstanceID>0</InstanceID><Channel>Master</Channel>{value}</u:{action}></s:Body></s:Envelope>"#
        );
        let place = place.unwrap_or(USUAL);
        format!(
            "POST {place} HTTP/1.1\r\nHost: television\r\nContent-Type: text/xml; charset=\"utf-8\"\r\n\
             SOAPAction: \"{SERVICE}#{action}\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }
}

/// Le texte de la première balise de ce nom.
fn tag<'a>(page: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = page.split_once(&format!("{name}>"))?;
    rest.split_once('<').map(|(value, _)| value.trim())
}

pub fn volume(page: &str) -> Option<u8> {
    tag(page, "CurrentVolume")?.parse().ok().filter(|level| *level <= 100)
}

pub fn muted(page: &str) -> Option<bool> {
    match tag(page, "CurrentMute")? {
        "1" => Some(true),
        "0" => Some(false),
        other => other.to_ascii_lowercase().parse().ok(),
    }
}

/// L'adresse du réglage du son, dans la page qui décrit le téléviseur.
pub fn place(page: &str) -> String {
    let service = page.split("<service>").find(|service| service.contains(SERVICE));
    let safe = |place: &&str| {
        place.starts_with('/') && place.len() <= 200 && place.bytes().all(|byte| byte.is_ascii_graphic())
    };
    service.and_then(|service| tag(service, "controlURL")).filter(safe).unwrap_or(USUAL).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read() {
        let page = |content: &str| format!("<s:Envelope><s:Body><u:R>{content}</u:R></s:Body></s:Envelope>");
        assert_eq!(volume(&page("<CurrentVolume>17</CurrentVolume>")), Some(17));
        assert_eq!(volume(&page("<CurrentVolume>170</CurrentVolume>")), None);
        assert_eq!(muted(&page("<CurrentMute>1</CurrentMute>")), Some(true));
        assert_eq!(muted(&page("<CurrentMute>False</CurrentMute>")), Some(false));
        assert_eq!(muted(&page("")), None);
    }

    #[test]
    fn the_control_is_found_in_the_description() {
        let service = |kind: &str, place: &str| {
            format!("<service><serviceType>{kind}</serviceType><controlURL>{place}</controlURL></service>")
        };
        let page = service("urn:a", "/a") + &service(SERVICE, "/son");
        assert_eq!(place(&page), "/son");
        assert_eq!(place(&service(SERVICE, "/a HTTP/1.1\r\nX: b")), USUAL);
        assert_eq!(place(""), USUAL);
    }

    #[test]
    fn a_question_is_written() {
        let sent = String::from_utf8(Ask::SetVolume(12).written(Some("/son"))).unwrap();
        let (head, body) = sent.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("POST /son HTTP/1.1\r\n") && head.contains("#SetVolume\""));
        assert!(head.contains(&format!("Content-Length: {}\r\n", body.len())));
        assert!(body.contains("<DesiredVolume>12</DesiredVolume>"));
        assert!(Ask::Where.written(None).starts_with(b"GET /dmr "));
    }
}
