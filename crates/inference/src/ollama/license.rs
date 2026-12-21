//! Conservative offline identification of complete license text. Check the
//! bytes against Ollama's manifest before calling this. Never accept an SPDX
//! label, URL, matching substring or a checkbox as proof of terms.
use anyhow::{Context, Result, bail, ensure};
use kithrail_core::ModelLicense;
use sha2::{Digest, Sha256};

// SHA-256 of whitespace-normalized English text in SPDX license-list-data
// v3.25.0/text/<id>.txt. For short licenses we separately validate the title
// and copyright notices, then compare every byte of the remaining terms.
// Apache variants include the repository's notice without the example
// appendix and the Qwen3 Ollama and official GGUF notices with attributed examples.
fn fingerprint(body: &str) -> String {
    let words = body.split_whitespace().collect::<Vec<_>>().join(" ");
    hex::encode(Sha256::digest(words.as_bytes()))
}

fn notice(line: &str) -> bool {
    let Some(holder) = line
        .strip_prefix("Copyright (c) ")
        .or_else(|| line.strip_prefix("Copyright © "))
        .or_else(|| line.strip_prefix("Copyright "))
    else {
        return false;
    };
    let Some((years, name)) = holder.split_once(' ') else {
        return false;
    };
    let year = |s: &str| s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit());
    let name = name.strip_suffix(". All rights reserved.").unwrap_or(name);
    // No arbitrary preamble or text following the terms. Restrict variable
    // lines to simple copyright credits. Odd layouts require review upstream.
    (year(years)
        || years
            .split_once('-')
            .is_some_and(|(a, b)| year(a) && year(b)))
        && !name.is_empty()
        && name.len() <= 128
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " .,&'-_()<>@".contains(c))
        && !name
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| {
                matches!(
                    word.to_ascii_lowercase().as_str(),
                    "no" | "not"
                        | "use"
                        | "terms"
                        | "only"
                        | "noncommercial"
                        | "commercial"
                        | "restrictions"
                        | "restricted"
                        | "except"
                        | "additional"
                        | "license"
                        | "rights"
                        | "prohibited"
                )
            })
}

pub(super) fn recognize(bytes: &[u8]) -> Result<ModelLicense> {
    use ModelLicense::*;
    let text = std::str::from_utf8(bytes).context("The model license is not readable UTF-8")?;
    ensure!(
        text.len() <= 128 * 1024,
        "The model license is too large to verify"
    );
    let full = fingerprint(text);
    match full.as_str() {
        "0ffddef9e48f8a09aed5caf2d44f7ba1c1be2d9b8e0a6f693b1635b2d5566645"
        | "59d8f0ba87ad9a2f1a431123c8d16646e5b89ba53653e818f16d136d77263c99"
        | "086e1278d2fc21159dbcf14a52d225423b7aa99d1b5ace0f12f652505fb2984f"
        | "36b32b83f8d953fb7e7526953b1ed984a0b18c94dd9d3fa93aca92a9d4e58c6b" => return Ok(Apache2),
        "50a0385d4606ed02586ea82f3307d8835cf2e76f7c2b70f5e2f340bd4a1e9fb3" => return Ok(CcBy4),
        "f23ccfdb0e95bbdf80624e9829c015d5e1fe423b40b6147d2571da5dcecdd0e1" => return Ok(CcByNc4),
        "05d9f1a0af61535887a399e161c9d14d1f898043b61d05fe4854ed8c6460179c" => return Ok(Cc0),
        _ => {}
    }
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .peekable();
    let title = match lines.peek().copied() {
        Some("MIT License" | "The MIT License (MIT)") => Some(Mit),
        Some("ISC License" | "ISC License:") => Some(Isc),
        Some("BSD 2-Clause License") => Some(Bsd2),
        Some("BSD 3-Clause License") => Some(Bsd3),
        _ => None,
    };
    if title.is_some() {
        lines.next();
    }
    let mut count = 0;
    while lines.peek().is_some_and(|s| notice(s)) {
        count += 1;
        lines.next();
    }
    if count > 0 && lines.peek() == Some(&"All rights reserved.") {
        lines.next();
    }
    let body = lines.collect::<Vec<_>>().join(" ");
    let id = match fingerprint(&body).as_str() {
        "fe2a9817987f862eaced948f0468c7f51d2fedfc48c5c505b246a49a3870e9a5" => Mit,
        "971850f7f84e5dc88bd6b52e0d0c1fbffdaec4eae2fd311b1511d42bf7855c51" => Bsd2,
        "70435d703f5e4bdca9a1fa6b9291501b0dd850d2ad5457b491ce936217b1e063" => Bsd3,
        "b5ae9dd7ed223a4abad7b534db90a1b14e2758916cd21fb01e4c690d8104503e" => Isc,
        _ => bail!(
            "Unknown or modified model license text. Choose a tag with a complete, recognized license."
        ),
    };
    ensure!(
        title.is_none_or(|t| t == id),
        "Conflicting model license title and terms"
    );
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terms_must_match_in_full() -> Result<()> {
        let mit = include_str!("../../../../packaging/licenses/mistralrs-0.8.1.txt");
        assert_eq!(recognize(mit.as_bytes())?, ModelLicense::Mit);
        assert_eq!(
            recognize(mit.replace('\n', "\r\n").as_bytes())?,
            ModelLicense::Mit
        );
        let apache = include_bytes!("../../../../packaging/licenses/Apache-2.0.txt");
        assert_eq!(recognize(apache)?, ModelLicense::Apache2);
        for changed in [
            format!("{mit}\nFor noncommercial use only."),
            format!("MIT\n{mit}"),
            "MIT".to_owned(),
            mit.replace("MIT License", "BSD 2-Clause License"),
            mit.replace("Eric Buehler", "For personal use only"),
        ] {
            assert!(recognize(changed.as_bytes()).is_err());
        }
        Ok(())
    }
}
