use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

pub const RELEASE_KEY: &str =
    "AAAAC3NzaC1lZDI1NTE5AAAAIP+ISffA65FDraUz9SoLB4izAR/GwuNESx607fQMnU7q";
pub const NAMESPACE: &str = "iec104-workbench-release";

const MAGIC: &[u8] = b"SSHSIG";
const VERSION: u32 = 1;
const ED25519: &[u8] = b"ssh-ed25519";
const ARMOR_BEGIN: &str = "-----BEGIN SSH SIGNATURE-----";
const ARMOR_END: &str = "-----END SSH SIGNATURE-----";

pub fn verify(message: &[u8], armored: &str, key: &str, namespace: &str) -> Result<(), String> {
    let key = STANDARD
        .decode(key)
        .map_err(|_| "the release key is not base64".to_string())?;
    let blob = dearmor(armored)?;
    let mut signature = Reader(&blob);
    if signature.take(MAGIC.len())? != MAGIC {
        return Err("not an SSH signature".into());
    }
    if signature.u32()? != VERSION {
        return Err("an SSH signature version this workbench does not know".into());
    }
    if signature.string()? != key.as_slice() {
        return Err("signed with another key".into());
    }
    if signature.string()? != namespace.as_bytes() {
        return Err("signed for another purpose".into());
    }
    let reserved = signature.string()?;
    let hash_name = signature.string()?;
    let hash = match hash_name {
        b"sha512" => &ring::digest::SHA512,
        b"sha256" => &ring::digest::SHA256,
        _ => return Err("an SSH signature hash this workbench does not know".into()),
    };
    let mut inner = Reader(signature.string()?);
    signature.end()?;
    if inner.string()? != ED25519 {
        return Err("not an Ed25519 signature".into());
    }
    let signed_bytes = inner.string()?;
    inner.end()?;
    let mut public = Reader(&key);
    if public.string()? != ED25519 {
        return Err("the release key is not an Ed25519 key".into());
    }
    let public_bytes = public.string()?;
    public.end()?;
    let mut signed = MAGIC.to_vec();
    put_string(&mut signed, namespace.as_bytes())?;
    put_string(&mut signed, reserved)?;
    put_string(&mut signed, hash_name)?;
    put_string(&mut signed, ring::digest::digest(hash, message).as_ref())?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, public_bytes)
        .verify(&signed, signed_bytes)
        .map_err(|_| "the signature does not match".into())
}

fn dearmor(armored: &str) -> Result<Vec<u8>, String> {
    let body = armored
        .trim()
        .strip_prefix(ARMOR_BEGIN)
        .and_then(|rest| rest.strip_suffix(ARMOR_END))
        .ok_or("not an SSH signature")?;
    let joined: String = body.split_whitespace().collect();
    STANDARD
        .decode(joined)
        .map_err(|_| "the signature is not base64".into())
}

fn put_string(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), String> {
    let length = u32::try_from(bytes.len()).map_err(|_| "a field is too long".to_string())?;
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let (head, rest) = self
            .0
            .split_at_checked(count)
            .ok_or("the signature is cut short")?;
        self.0 = rest;
        Ok(head)
    }

    fn u32(&mut self) -> Result<u32, String> {
        let bytes: [u8; 4] = self
            .take(4)?
            .try_into()
            .map_err(|_| "the signature is cut short".to_string())?;
        Ok(u32::from_be_bytes(bytes))
    }

    fn string(&mut self) -> Result<&'a [u8], String> {
        let length = usize::try_from(self.u32()?).map_err(|_| "a field is too long".to_string())?;
        self.take(length)
    }

    fn end(&self) -> Result<(), String> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err("the signature has trailing data".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD_NO_PAD;

    const SUMS: &[u8] = include_bytes!("../testdata/release-signature/SHA256SUMS");
    const TEST_KEY: &str = include_str!("../testdata/release-signature/test_key.pub");
    const GOOD: &str = include_str!("../testdata/release-signature/good.sig");
    const OTHER_NAMESPACE: &str = include_str!("../testdata/release-signature/namespace.sig");
    const OTHER_KEY: &str = include_str!("../testdata/release-signature/other_key.sig");

    fn test_key() -> &'static str {
        TEST_KEY.split_whitespace().nth(1).unwrap()
    }

    #[test]
    fn accepts_a_signature_made_by_ssh_keygen() {
        assert_eq!(verify(SUMS, GOOD, test_key(), NAMESPACE), Ok(()));
    }

    #[test]
    fn refuses_a_changed_message() {
        let mut changed = SUMS.to_vec();
        changed[0] ^= 1;
        assert_eq!(
            verify(&changed, GOOD, test_key(), NAMESPACE),
            Err("the signature does not match".into())
        );
    }

    #[test]
    fn refuses_a_signature_for_another_namespace() {
        assert_eq!(
            verify(SUMS, OTHER_NAMESPACE, test_key(), NAMESPACE),
            Err("signed for another purpose".into())
        );
    }

    #[test]
    fn refuses_a_signature_by_another_key() {
        assert_eq!(
            verify(SUMS, OTHER_KEY, test_key(), NAMESPACE),
            Err("signed with another key".into())
        );
        assert_eq!(
            verify(SUMS, GOOD, RELEASE_KEY, NAMESPACE),
            Err("signed with another key".into())
        );
    }

    #[test]
    fn refuses_a_cut_or_damaged_signature() {
        let lines: Vec<&str> = GOOD.lines().collect();
        let cut = format!(
            "{}\n{}\n{}\n{}",
            lines[0],
            lines[1],
            lines[2],
            lines[lines.len() - 1]
        );
        assert_eq!(
            verify(SUMS, &cut, test_key(), NAMESPACE),
            Err("the signature is cut short".into())
        );
        assert!(verify(SUMS, "", test_key(), NAMESPACE).is_err());
        let flipped = GOOD.replacen("zouBpiza", "zouBpjza", 1);
        assert_ne!(flipped, GOOD);
        assert_eq!(
            verify(SUMS, &flipped, test_key(), NAMESPACE),
            Err("the signature does not match".into())
        );
    }

    #[test]
    fn the_release_key_is_the_release_signing_key() {
        let digest = ring::digest::digest(
            &ring::digest::SHA256,
            &STANDARD.decode(RELEASE_KEY).unwrap(),
        );
        assert_eq!(
            format!("SHA256:{}", STANDARD_NO_PAD.encode(digest)),
            "SHA256:rQmcqkV2EeuWlmYSbln204Ti+pr/p51qVezdFLJESvs"
        );
    }
}
