//! Navicat's connection export (`.ncx`, File ▸ Export Connections): XML with
//! one `<Connection …/>` element per connection, fields as attributes.
//! Exported passwords are encrypted with keys built into Navicat: AES-128-CBC
//! since Navicat 12, Blowfish before. (Newer Windows builds can bind them to
//! the machine; those cannot be read and are left out.)

use crate::util::{Fields, candidate, hex, product_named, tunnel};
use crate::{Import, Skipped, Source};

pub fn parse(xml: &str) -> Result<Import, String> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| format!("the Navicat file is not valid XML: {e}"))?;
    let mut import = Import::new(Source::Navicat);
    for node in doc.descendants().filter(|n| n.has_tag_name("Connection")) {
        let attr = |k: &str| {
            node.attribute(k)
                .map(str::to_owned)
                .filter(|v| !v.is_empty())
        };
        let name = attr("ConnectionName").unwrap_or_default();
        let kind = attr("ConnType").unwrap_or_default();
        let Some(product) = product_named(&kind) else {
            import.skipped.push(Skipped {
                name,
                reason: format!("{kind} is not supported yet"),
            });
            continue;
        };
        let yes = |k: &str| attr(k).is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let ssh = yes("SSH")
            .then(|| {
                let key = (attr("SSH_AuthenMethod").as_deref() == Some("PUBLICKEY"))
                    .then(|| attr("SSH_PrivateKey"))
                    .flatten();
                tunnel(
                    attr("SSH_Host"),
                    attr("SSH_Port").and_then(|p| p.parse().ok()),
                    attr("SSH_UserName"),
                    key,
                    attr("SSH_Password").and_then(|p| decrypt(&p)),
                )
            })
            .flatten();
        let fields = Fields {
            name: name.clone(),
            host: attr("Host").unwrap_or_default(),
            port: attr("Port").and_then(|p| p.parse().ok()),
            user: attr("UserName"),
            password: attr("Password").and_then(|p| decrypt(&p)),
            database: attr("Database").or_else(|| attr("InitialDatabase")),
            file: attr("DatabaseFileName"),
            ssh,
            tls: yes("SSL").then_some(true),
            ..Fields::default()
        };
        match candidate(
            product,
            fields,
            "The export has no password for it (or one bound to the other computer): enter \
             it the first time you connect.",
        ) {
            Ok(c) => import.candidates.push(c),
            Err(reason) => import.skipped.push(Skipped { name, reason }),
        }
    }
    if import.candidates.is_empty() && import.skipped.is_empty() {
        return Err("This file has no Navicat connections.".into());
    }
    Ok(import)
}

/// A Navicat password (hex): the Navicat 12+ form, else the older one.
pub(crate) fn decrypt(stored: &str) -> Option<String> {
    let data = hex(stored)?;
    let text = aes_form(&data).or_else(|| blowfish_form(&data))?;
    // Garbage from the wrong form is not a password.
    (!text.is_empty() && !text.chars().any(char::is_control)).then_some(text)
}

fn aes_form(data: &[u8]) -> Option<String> {
    use aes::Aes128;
    use cbc::cipher::block_padding::Pkcs7;
    use cbc::cipher::{BlockDecryptMut, KeyIvInit};
    let mut buf = data.to_vec();
    let plain =
        cbc::Decryptor::<Aes128>::new(b"libcckeylibcckey".into(), b"libcciv libcciv ".into())
            .decrypt_padded_mut::<Pkcs7>(&mut buf)
            .ok()?;
    String::from_utf8(plain.to_vec()).ok()
}

/// Navicat 11: Blowfish keyed by SHA-1 of `3DC5CA39`, chained by XOR.
fn blowfish_form(data: &[u8]) -> Option<String> {
    use blowfish::Blowfish;
    use blowfish::cipher::{Array, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
    use sha1::Digest as _;
    let key = sha1::Sha1::digest(b"3DC5CA39");
    let cipher: Blowfish = Blowfish::new_from_slice(&key).ok()?;
    let mut cv = Array::from([0xFFu8; 8]);
    cipher.encrypt_block(&mut cv);
    let mut out = Vec::with_capacity(data.len());
    let (blocks, tail) = data.as_chunks::<8>();
    for c in blocks {
        let mut block = Array::from(*c);
        cipher.decrypt_block(&mut block);
        out.extend(block.iter().zip(cv.iter()).map(|(p, v)| p ^ v));
        for (v, b) in cv.iter_mut().zip(c) {
            *v ^= b;
        }
    }
    if !tail.is_empty() {
        cipher.encrypt_block(&mut cv);
        out.extend(tail.iter().zip(cv.iter()).map(|(c, v)| c ^ v));
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use rowlens_core::Product;

    use super::*;

    fn aes_encrypt(text: &str) -> String {
        use aes::Aes128;
        use cbc::cipher::block_padding::Pkcs7;
        use cbc::cipher::{BlockEncryptMut, KeyIvInit};
        let mut buf = text.as_bytes().to_vec();
        buf.resize(text.len() + 16, 0);
        let ct =
            cbc::Encryptor::<Aes128>::new(b"libcckeylibcckey".into(), b"libcciv libcciv ".into())
                .encrypt_padded_mut::<Pkcs7>(&mut buf, text.len())
                .unwrap();
        ct.iter().map(|b| format!("{b:02X}")).collect()
    }

    fn blowfish_encrypt(text: &str) -> String {
        use blowfish::Blowfish;
        use blowfish::cipher::{Array, BlockCipherEncrypt, KeyInit};
        use sha1::Digest as _;
        let cipher: Blowfish = Blowfish::new_from_slice(&sha1::Sha1::digest(b"3DC5CA39")).unwrap();
        let mut cv = Array::from([0xFFu8; 8]);
        cipher.encrypt_block(&mut cv);
        let mut out = Vec::new();
        let (blocks, tail) = text.as_bytes().as_chunks::<8>();
        for p in blocks {
            let mut block = Array::from(*p);
            for (b, v) in block.iter_mut().zip(cv.iter()) {
                *b ^= v;
            }
            cipher.encrypt_block(&mut block);
            for (v, c) in cv.iter_mut().zip(block.iter()) {
                *v ^= c;
            }
            out.extend(block);
        }
        if !tail.is_empty() {
            cipher.encrypt_block(&mut cv);
            out.extend(tail.iter().zip(cv.iter()).map(|(p, v)| p ^ v));
        }
        out.iter().map(|b| format!("{b:02X}")).collect()
    }

    #[test]
    fn both_password_forms_decrypt() {
        assert_eq!(decrypt(&aes_encrypt("s3cret!")).as_deref(), Some("s3cret!"));
        assert_eq!(
            decrypt(&blowfish_encrypt("longer password")).as_deref(),
            Some("longer password")
        );
        assert_eq!(decrypt("zz"), None);
    }

    #[test]
    fn reads_an_export() {
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<Connections Ver="1.5">
  <Connection ConnectionName="Shop" ConnType="POSTGRESQL" Host="pg.example.com" Port="5433"
    Database="shop" UserName="ana" Password="{}" SSH="true" SSH_Host="gw" SSH_Port="22"
    SSH_UserName="ana" SSH_AuthenMethod="PASSWORD" SSH_Password=""/>
  <Connection ConnectionName="Lite" ConnType="SQLITE" DatabaseFileName="/tmp/a.db"/>
  <Connection ConnectionName="Ora" ConnType="ORACLE" Host="o"/>
</Connections>"#,
            aes_encrypt("s3cret")
        );
        let import = parse(&xml).unwrap();
        assert_eq!(import.source, Source::Navicat);
        assert_eq!(import.candidates.len(), 2);
        let shop = &import.candidates[0].config;
        assert_eq!(
            (shop.port, shop.password.as_deref()),
            (Some(5433), Some("s3cret"))
        );
        assert_eq!(shop.ssh.as_ref().unwrap().host, "gw");
        assert_eq!(import.candidates[1].config.product(), Product::Sqlite);
        assert_eq!(import.skipped[0].name, "Ora");
        assert!(parse("<Connections/>").is_err());
    }
}
