//! La preuve que Genkano connaît le code affiché, sans jamais l'envoyer (SRP-6a,
//! groupe de 3072 bits, SHA-512).

use crypto_bigint::modular::ConstMontyForm;
use crypto_bigint::{U3072, const_monty_params};
use sha2::{Digest, Sha512};

const USER: &[u8] = b"Pair-Setup";
const SIZE: usize = 384;
const GENERATOR: u8 = 5;
const PRIME: &str = "\
    FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DD\
    EF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED\
    EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE45B3DC2007CB8A163BF0598DA48361C55D39A69163FA8FD24CF5F\
    83655D23DCA3AD961C62F356208552BB9ED529077096966D670C354E4ABC9804F1746C08CA18217C32905E462E36CE3B\
    E39E772C180E86039B2783A2EC07A28FB5C55DF06F4C52C9DE2BCBF6955817183995497CEA956AE515D2261898FA0510\
    15728E5A8AAAC42DAD33170D04507A33A85521ABDF1CBA64ECFB850458DBEF0A8AEA71575D060C7DB3970F85A6E1E4C7\
    ABF5AE8CDB0933D71E8C94E04A25619DCEE3D2261AD2EE6BF12FFA06D98A0864D87602733EC86A64521F2B18177B200C\
    BBE117577A615D6C770988C0BAD946E208E24FA074E5AB3143DB5BFCE0FD108E4B82D120A93AD2CAFFFFFFFFFFFFFFFF\
    ";

const_monty_params!(Group, U3072, PRIME, "Les entiers modulo ce nombre premier.");

type Number = ConstMontyForm<Group, { U3072::LIMBS }>;
type Hash = [u8; 64];

/// Ce que Genkano envoie, et ce qu'il attend en retour.
pub(crate) struct Proof {
    pub(crate) public: Vec<u8>,
    pub(crate) proof: Hash,
    /// La preuve que l'appareil connaît aussi le code.
    pub(crate) expected: Hash,
    /// Le secret que les deux partagent.
    pub(crate) key: Hash,
}

fn hash(parts: &[&[u8]]) -> Hash {
    parts.iter().fold(Sha512::new(), |hash, part| hash.chain_update(part)).finalize().into()
}

/// Lit un nombre gros-boutiste, ou rien s'il est trop long.
fn number(bytes: &[u8]) -> Option<U3072> {
    let mut whole = [0; SIZE];
    let start = SIZE.checked_sub(bytes.len())?;
    whole[start..].copy_from_slice(bytes);
    Some(U3072::from_be_slice(&whole))
}

/// Un nombre sans ses zéros de tête, tel que les appareils Apple le hachent.
fn short(bytes: &[u8]) -> &[u8] {
    let zeros = bytes.iter().take_while(|byte| **byte == 0).count();
    &bytes[zeros..]
}

fn bytes(number: &Number) -> Vec<u8> {
    number.retrieve().to_be_bytes().as_ref().to_vec()
}

/// Répond à l'appareil avec ce code. `secret` ne sert qu'une fois.
pub(crate) fn proof(code: &str, salt: &[u8], theirs: &[u8], secret: &[u8; 32]) -> Option<Proof> {
    let generator = Number::new(&U3072::from_u8(GENERATOR));
    let secret = number(secret)?;
    let public = bytes(&generator.pow_bounded_exp(&secret, 256));
    let public_theirs = Number::new(&number(theirs)?);
    let theirs = bytes(&public_theirs);
    if short(&theirs).is_empty() {
        return None;
    }

    let prime = Number::MODULUS.as_ref().to_be_bytes();
    let mut padded = [0; SIZE];
    padded[SIZE - 1] = GENERATOR;
    let multiplier = Number::new(&number(&hash(&[prime.as_ref(), &padded]))?);
    let mixed = number(&hash(&[&public, &theirs]))?;
    if mixed == U3072::ZERO {
        return None;
    }
    let password = number(&hash(&[salt, &hash(&[USER, b":", code.as_bytes()])]))?;

    let base = public_theirs - multiplier * generator.pow_bounded_exp(&password, 512);
    let exponent = secret.wrapping_add(&mixed.wrapping_mul(&password));
    let shared = bytes(&base.pow_bounded_exp(&exponent, 1025));
    let key = hash(&[short(&shared)]);

    let mut group = hash(&[prime.as_ref()]);
    group.iter_mut().zip(hash(&[&[GENERATOR]])).for_each(|(one, other)| *one ^= other);
    let proof = hash(&[&group, &hash(&[USER]), salt, short(&public), short(&theirs), &key]);
    let expected = hash(&[short(&public), &proof, &key]);
    Some(Proof { public, proof, expected, key })
}

/// L'appareil, pour les essais.
#[cfg(any(test, feature = "simulated"))]
#[allow(clippy::unwrap_used)]
pub(crate) mod device {
    use super::*;

    /// L'autre bout de l'échange, tel que l'appareil le calcule.
    pub(crate) struct Device {
        pub(crate) salt: [u8; 16],
        pub(crate) public: Vec<u8>,
        pub(crate) shared: Option<Hash>,
        secret: U3072,
        verifier: Number,
    }

    impl Device {
        pub(crate) fn new(code: &str) -> Self {
            let salt: [u8; 16] = crate::crypto::random().unwrap();
            let secret = number(&crate::crypto::random::<32>().unwrap()).unwrap();
            let generator = Number::new(&U3072::from_u8(GENERATOR));
            let password = number(&hash(&[&salt, &hash(&[USER, b":", code.as_bytes()])])).unwrap();
            let verifier = generator.pow(&password);
            let mut padded = [0; SIZE];
            padded[SIZE - 1] = GENERATOR;
            let multiplier = number(&hash(&[Number::MODULUS.as_ref().to_be_bytes().as_ref(), &padded])).unwrap();
            let public = bytes(&(Number::new(&multiplier) * verifier + generator.pow(&secret)));
            Self { salt, public, shared: None, secret, verifier }
        }

        /// Vérifie la preuve de Genkano, et rend celle de l'appareil.
        pub(crate) fn checked(&mut self, theirs: &[u8], proof: &[u8]) -> Option<Hash> {
            let mixed = number(&hash(&[theirs, &self.public])).unwrap();
            let base = Number::new(&number(theirs).unwrap()) * self.verifier.pow(&mixed);
            let key = hash(&[short(&bytes(&base.pow(&self.secret)))]);
            let mut group = hash(&[Number::MODULUS.as_ref().to_be_bytes().as_ref()]);
            group.iter_mut().zip(hash(&[&[GENERATOR]])).for_each(|(one, other)| *one ^= other);
            let expected = hash(&[&group, &hash(&[USER]), &self.salt, short(theirs), short(&self.public), &key]);
            self.shared = (expected[..] == *proof).then_some(key);
            self.shared.map(|key| hash(&[short(theirs), proof, &key]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Un échange complet calculé par une autre bibliothèque (srptools, Python).
    const SECRET: &str = "e487cb59d31ac550471e81f00f6928e01dda08e974a004f49e61f5d105284d20";
    const SALT: &str = "\
        2a290886645ef4ade1c6166d1696c6d7\
        ";
    const B: &str = "\
        1b181942065bd0f82a38f5a18851ff3e9bd3f2119eb7061397d463f95da2e09266a4b28c28e94f03a8403f0cb1ccfcb3\
        abdf3e2ea44a2b422653896713f5410d13f073a0ee41e011de64e10fe0307d1896751c8670c23a7b9ad5ec3d314593b9\
        ce8f58f631c50c3d028a6e4ae1d0e0555f1fba8f5e9ae56c01620d7073afa48a88064664208b369136122f3eedcebbe5\
        3d558ea5ebe2be8eca18926572c26ad8f06075d8aaca2cec13c902d281551bccd993fbf3cb022890d45c5838d2e48207\
        bc2d2b9828a716bbd9538caa60ad7dae784a9bf2ccbf408e4616cdbff9b9ff04db697e71db49103868748f31c3c5e6a2\
        acaff92ca604565559250ff7af0cca0a4d7e8d38cd04806280b4eb623467b5a95048e55b244268bbce1cab6713958f29\
        f7947852b4fd5b3b018fd392a63e3b8a32223234112c3d2b73e77ae76fc0a8c23a6bc4784612925f46bc57f3701fa0c2\
        8fc3c8412ceaa606f07505643d2649d9426bf6a591491a8de48567341ad2702738b1b86931263c56679680b8c5a6cb33\
        ";
    const A: &str = "\
        318f8c1eaf8a5e61a984b9ac6c8a73247ee49afad18609f90432988d4fe4a3eb36ad85120d7b94e40c5da180e3db30a1\
        60492a976ba4e437c3d914bc1aae671215bdbfc8ed67a5b1c6a8db23391e73e7f8c8c07e212ce7a52e7acb300ded6e3e\
        ddd1c4bd3b7fcba4e11b98f3c8ee3039e3e3208b0df0d65984e513d5ea3e711a901b234384eed91006f02f7adaa469bc\
        c3f84fc40a399e94128eb51063acee079022507da3d6c5234b3af7291af67042574f2a17f9feeeec73fba22f394f713f\
        5a749c02bb520081c48cc7765fe8edc22affc9514104740ef5e4ce1ca6854df844afadc350c8bb33b48bc142f1e97232\
        4eef15932e5e349294295a39826b6bc936b4528b3a5853c572d8404427a647c4f60ec5c180c6658d12b9f6cb2c017c79\
        da9702aa440328d84b4aa3485d26fcd8fed77dad3f1224bd3f6b339071734948531ca9b2c57d8dbcb3c326021bc66fc9\
        c7595333b60147425023b05999d82134ef7441a1a5aef9abe1df3f4e9fdb312c7df56628a73cb9be07f8e7f13821c8de\
        ";
    const M1: &str = "\
        251b5dc399c06e1ad0683991fe590f9204a5a48a292c9a3bf25c9d61b88a42fa7a4c333c37ddba052808b5dfa2cb5e25\
        101880a890fce392730fd4896d6ab665\
        ";
    const M2: &str = "\
        5cb9c814a827ee271264e0b6563922d1e97c6d6c2fea7e10a381730b0b5d6c13b9eae26dcd820989c28a49e96be35208\
        998ff60ebb8139e9bcfc22f823c4b119\
        ";
    const K: &str = "\
        471af18156e7ea38af4c7beed5dce46405bbed0b2490d3287cd986feed0656ffd764ca4184b71d6820b356d65045f777\
        b4ac05e5e8875394674f0e92513810f1\
        ";

    fn read(hex: &str) -> Vec<u8> {
        (0..hex.len() / 2).map(|at| u8::from_str_radix(&hex[2 * at..2 * at + 2], 16).unwrap()).collect()
    }

    #[test]
    fn another_library_finds_the_same_secret() {
        let secret = read(SECRET).try_into().unwrap();
        let found = proof("1111", &read(SALT), &read(B), &secret).unwrap();
        assert_eq!(found.public, read(A));
        assert_eq!(found.key[..], read(K));
        assert_eq!(found.proof[..], read(M1));
        assert_eq!(found.expected[..], read(M2));
        // Un autre code donne une autre preuve.
        assert_ne!(proof("1112", &read(SALT), &read(B), &secret).unwrap().proof, found.proof);
    }

    #[test]
    fn a_trap_is_refused() {
        // Avec ces valeurs, l'appareil connaîtrait le secret sans le code.
        let prime = Number::MODULUS.as_ref().to_be_bytes();
        for wrong in [&[][..], &[0; 384], prime.as_ref(), &[1; 385]] {
            assert!(proof("1111", &[1; 16], wrong, &[7; 32]).is_none());
        }
    }
}
