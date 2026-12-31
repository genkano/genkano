//! Juste assez de HTTP pour poser une question par connexion.

/// Un téléviseur n'envoie jamais autant.
const MAX_ANSWER: usize = 256 * 1024;

/// La réponse n'est pas du HTTP, ou elle est trop longue.
#[derive(Debug, PartialEq, Eq)]
pub struct NotHttp;

/// Le début d'une réponse, et l'endroit où il finit.
pub struct Head<'a> {
    pub status: u16,
    pub length: usize,
    lines: &'a str,
}

impl<'a> Head<'a> {
    /// Rend `None` tant que le début n'est pas complet.
    pub fn read(received: &'a [u8]) -> Result<Option<Self>, NotHttp> {
        if !received.iter().zip(b"HTTP/1.").all(|(heard, expected)| heard == expected) {
            return Err(NotHttp);
        }
        let Some(end) = received.windows(4).position(|bytes| bytes == b"\r\n\r\n") else {
            return if received.len() > MAX_ANSWER { Err(NotHttp) } else { Ok(None) };
        };
        let text = str::from_utf8(&received[..end]).map_err(|_| NotHttp)?;
        let (first, lines) = text.split_once("\r\n").unwrap_or((text, ""));
        let status = first.split(' ').nth(1).and_then(|status| status.parse().ok()).ok_or(NotHttp)?;
        Ok(Some(Self { status, length: end + 4, lines }))
    }

    fn header(&self, wanted: &str) -> Option<&'a str> {
        let mut headers = self.lines.split("\r\n").filter_map(|line| line.split_once(':'));
        headers.find(|(name, _)| name.eq_ignore_ascii_case(wanted)).map(|(_, value)| value.trim())
    }
}

/// Une réponse qui arrive par morceaux.
#[derive(Debug, Default)]
pub struct Answer(Vec<u8>);

impl Answer {
    pub fn add(&mut self, data: &[u8]) {
        self.0.extend_from_slice(data);
    }

    /// Le statut et le texte, une fois tout arrivé. `ended` : la connexion est
    /// fermée, il ne viendra plus rien.
    pub fn read(&self, ended: bool) -> Result<Option<(u16, String)>, NotHttp> {
        if self.0.len() > MAX_ANSWER {
            return Err(NotHttp);
        }
        let Some(head) = Head::read(&self.0)? else { return if ended { Err(NotHttp) } else { Ok(None) } };
        let body = &self.0[head.length..];
        let chunked = head.header("transfer-encoding").is_some_and(|how| how.eq_ignore_ascii_case("chunked"));
        let body = if chunked {
            joined(body)?
        } else {
            match head.header("content-length").map(str::parse::<usize>) {
                Some(length) => body.get(..length.map_err(|_| NotHttp)?).map(<[u8]>::to_vec),
                None => ended.then(|| body.to_vec()),
            }
        };
        match body {
            Some(body) => Ok(Some((head.status, String::from_utf8_lossy(&body).into_owned()))),
            None if ended => Err(NotHttp),
            None => Ok(None),
        }
    }
}

/// Recolle les morceaux annoncés par leur longueur, ou rend `None` s'il en manque.
fn joined(mut rest: &[u8]) -> Result<Option<Vec<u8>>, NotHttp> {
    let mut whole = Vec::new();
    loop {
        let Some(end) = rest.windows(2).position(|bytes| bytes == b"\r\n") else { return Ok(None) };
        let length = str::from_utf8(&rest[..end]).ok().and_then(|line| line.split(';').next());
        let length = length.and_then(|length| usize::from_str_radix(length.trim(), 16).ok());
        let length = length.filter(|length| *length <= MAX_ANSWER).ok_or(NotHttp)?;
        if length == 0 {
            return Ok(Some(whole));
        }
        let Some(piece) = rest.get(end + 2..end + 2 + length) else { return Ok(None) };
        whole.extend_from_slice(piece);
        rest = rest.get(end + 4 + length..).unwrap_or_default();
    }
}

/// Demande une page. L'extension ne connaît pas l'adresse du téléviseur, qui n'en
/// a pas besoin : une seule machine répond à cette connexion.
pub fn get(path: &str) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: television\r\nAccept: */*\r\nConnection: close\r\n\r\n").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(pieces: &[&str], ended: bool) -> Result<Option<(u16, String)>, NotHttp> {
        let mut answer = Answer::default();
        pieces.iter().for_each(|piece| answer.add(piece.as_bytes()));
        answer.read(ended)
    }

    fn body(text: &str) -> Result<Option<(u16, String)>, NotHttp> {
        Ok(Some((200, text.into())))
    }

    #[test]
    fn an_answer_waits_for_its_end() {
        let sized = ["HTTP/1.1 200 OK\r\nContent-", "length: 4\r\n\r\nab", "cd"];
        assert_eq!(read(&sized[..1], false), Ok(None));
        assert_eq!(read(&sized[..2], false), Ok(None));
        assert_eq!(read(&sized[..2], true), Err(NotHttp));
        assert_eq!(read(&sized, false), body("abcd"));
        let open = ["HTTP/1.0 200 OK\r\n\r\nab"];
        assert_eq!(read(&open, false), Ok(None));
        assert_eq!(read(&open, true), body("ab"));
        let pieces =
            ["HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n", "a;x\r\n0123456789\r\n0\r\n\r\n"];
        assert_eq!(read(&pieces[..1], false), Ok(None));
        assert_eq!(read(&pieces, false), body("abc0123456789"));
    }

    #[test]
    fn something_else_is_refused() {
        for wrong in ["SSH-2.0", "HTTP/1.1 oui\r\n\r\n", "HTTP/1.1 200\r\nContent-Length: -1\r\n\r\n"] {
            assert_eq!(read(&[wrong], false), Err(NotHttp));
        }
        let huge = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\n";
        assert_eq!(read(&[huge], false), Err(NotHttp));
        assert_eq!(read(&["HTTP/1.1 200 ", &"a".repeat(MAX_ANSWER)], false), Err(NotHttp));
        assert_eq!(read(&[""], true), Err(NotHttp));
    }
}
