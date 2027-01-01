//! Les champs échangés pendant l'association, chacun avec son numéro et sa taille.

pub(crate) const METHOD: u8 = 0;
pub(crate) const IDENTIFIER: u8 = 1;
pub(crate) const SALT: u8 = 2;
pub(crate) const PUBLIC_KEY: u8 = 3;
pub(crate) const PROOF: u8 = 4;
pub(crate) const ENCRYPTED: u8 = 5;
pub(crate) const STEP: u8 = 6;
pub(crate) const ERROR: u8 = 7;
pub(crate) const SIGNATURE: u8 = 10;
pub(crate) const INFO: u8 = 17;

const LONGEST: usize = 255;

pub(crate) struct Fields(Vec<(u8, Vec<u8>)>);

impl Fields {
    pub(crate) fn read(mut bytes: &[u8]) -> Option<Self> {
        let mut fields: Vec<(u8, Vec<u8>)> = Vec::new();
        let mut continues = false;
        while let [tag, length, rest @ ..] = bytes {
            let (value, rest) = rest.split_at_checked(usize::from(*length))?;
            // Une longue valeur est coupée en morceaux pleins, sauf le dernier.
            match fields.last_mut().filter(|(last, _)| continues && last == tag) {
                Some((_, whole)) => whole.extend(value),
                None => fields.push((*tag, value.to_vec())),
            }
            continues = value.len() == LONGEST;
            bytes = rest;
        }
        bytes.is_empty().then_some(Self(fields))
    }

    pub(crate) fn get(&self, tag: u8) -> Option<&[u8]> {
        self.0.iter().find(|(known, _)| *known == tag).map(|(_, value)| value.as_slice())
    }
}

pub(crate) fn written(fields: &[(u8, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (tag, value) in fields {
        if value.is_empty() {
            out.extend([*tag, 0]);
        }
        for piece in value.chunks(LONGEST) {
            out.extend([*tag, piece.len() as u8]);
            out.extend(piece);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_field_is_split_and_joined() {
        let long = vec![9; 384];
        let bytes = written(&[(STEP, &[3]), (PUBLIC_KEY, &long), (PROOF, &[])]);
        assert_eq!(bytes.len(), 3 + 384 + 4 + 2);
        let fields = Fields::read(&bytes).unwrap();
        assert_eq!(fields.get(PUBLIC_KEY), Some(long.as_slice()));
        assert_eq!((fields.get(STEP), fields.get(PROOF)), (Some(&[3][..]), Some(&[][..])));
        assert_eq!(fields.get(ERROR), None);
        for wrong in [&[6][..], &[6, 2, 1]] {
            assert!(Fields::read(wrong).is_none());
        }
    }
}
