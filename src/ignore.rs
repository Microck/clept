//! Built-in secret detection and user-configured regex ignore rules for copied text.

use std::sync::OnceLock;

use regex_lite::Regex;

use crate::settings::Settings;
use crate::store::{Clip, Kind};

/// High-confidence patterns for common credentials and private keys, designed for near-zero false positives.
const SECRET_PATTERNS: &[&str] = &[
    r"-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY(?: BLOCK)?-----",
    r"\bgh[pousr]_[A-Za-z0-9]{30,}\b",
    r"\bgithub_pat_[A-Za-z0-9_]{20,}\b",
    r"\bAKIA[0-9A-Z]{16}\b",
    r"\bxox[baprs]-[0-9A-Za-z-]{9,}[0-9A-Za-z]\b",
    r"\bsk-ant-[A-Za-z0-9_-]{20,}",
    r"\bsk-proj-[A-Za-z0-9_-]{20,}",
    r"\bsk-[A-Za-z0-9]{20,}\b",
    r"\b[sr]k_live_[A-Za-z0-9]{20,}\b",
    r"\bglpat-[A-Za-z0-9_-]{20,}",
    r"\bnpm_[A-Za-z0-9]{30,}\b",
    r"\bAIza[0-9A-Za-z_-]{35}(?:[^0-9A-Za-z_-]|$)",
];

fn secret_regex() -> &'static Regex {
    static SECRETS: OnceLock<Regex> = OnceLock::new();
    SECRETS.get_or_init(|| {
        let combined = SECRET_PATTERNS.iter().map(|pattern| format!("(?:{pattern})")).collect::<Vec<_>>().join("|");
        Regex::new(&combined).expect("built-in secret patterns are valid")
    })
}

/// Validates a user-supplied regex pattern for ignore-regex.
pub fn validate_regex(pattern: &str) -> Result<(), regex_lite::Error> {
    Regex::new(pattern).map(drop)
}

/// Whether text contains a high-confidence credential or private key.
pub fn looks_like_secret(text: &str) -> bool {
    secret_regex().is_match(text)
}

/// Compiled ignore rules cached alongside Settings so copies never recompile regexes.
#[derive(Debug, Default)]
pub struct CompiledIgnore {
    skip_secrets: bool,
    patterns: Vec<Regex>,
}

impl CompiledIgnore {
    fn compile_patterns(patterns: &[String]) -> impl Iterator<Item = Result<Regex, regex_lite::Error>> + '_ {
        patterns.iter().filter(|pattern| !pattern.is_empty()).map(|pattern| Regex::new(pattern))
    }

    pub fn compile(skip_secrets: bool, patterns: &[String]) -> Result<Self, regex_lite::Error> {
        Ok(Self { skip_secrets, patterns: Self::compile_patterns(patterns).collect::<Result<_, _>>()? })
    }

    pub fn from_settings(settings: &Settings) -> Self {
        Self { skip_secrets: settings.skip_secrets, patterns: Self::compile_patterns(&settings.ignore_regex).flatten().collect() }
    }

    pub fn is_active(&self) -> bool {
        self.skip_secrets || !self.patterns.is_empty()
    }

    pub fn ignores_text(&self, text: &str) -> bool {
        if self.skip_secrets && looks_like_secret(text) {
            return true;
        }
        self.patterns.iter().any(|pattern| pattern.is_match(text))
    }

    /// Checks the full UTF-8 text payload of a text clip so secrets past Clip::TEXT_MAX are also caught.
    pub fn ignores_clip(&self, clip: &Clip) -> bool {
        if !self.is_active() || clip.kind != Kind::Text {
            return false;
        }
        match clip.formats.first().and_then(|(_, bytes)| std::str::from_utf8(bytes).ok()) {
            Some(full) => self.ignores_text(full),
            None => self.ignores_text(&clip.text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{FILES, PNG, TEXT};

    const SAMPLE_AWS: &str = concat!("AK", "IAIOSFODNN7EXAMPLE");

    fn text_clip(full: &str) -> Clip {
        let preview = full[..full.floor_char_boundary(Clip::TEXT_MAX)].to_owned();
        Clip { kind: Kind::Text, size: (0, 0), text: preview, formats: vec![(TEXT.into(), full.as_bytes().to_vec())] }
    }

    #[test]
    fn built_in_secret_detector_catches_all_supported_credential_formats() {
        // Synthetic samples are assembled with concat! so secret scanners never flag literal test fixtures.
        let secrets = [
            concat!("-----BEGIN ", "PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw"),
            concat!("-----BEGIN RSA ", "PRIVATE KEY-----\nMIIEpAIBAAKCAQEA"),
            concat!("-----BEGIN EC ", "PRIVATE KEY-----\nMHcCAQEEI"),
            concat!("-----BEGIN OPENSSH ", "PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjE="),
            concat!("-----BEGIN ENCRYPTED ", "PRIVATE KEY-----\nMIIFLTBXBgkqhkiG9w0BBQ0w"),
            concat!("-----BEGIN PGP ", "PRIVATE KEY BLOCK-----\nlQOYBG..."),
            concat!("ghp", "_1234567890abcdefghijklmnopqrstuvwxyz"),
            concat!("gho", "_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"),
            concat!("ghu", "_aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789"),
            concat!("ghs", "_0123456789abcdef0123456789abcdef0123"),
            concat!("ghr", "_9876543210fedcba9876543210fedcba9876"),
            concat!("token=github_", "pat_11ABCDEFG0123456789012_abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMN"),
            concat!("AWS_ACCESS_KEY_ID=AK", "IAIOSFODNN7EXAMPLE"),
            concat!("xoxb", "-123456789012-1234567890123-aBcDeFgHiJkLmNoPqRsTuVwX"),
            concat!("xoxa", "-2-123456789012-abcdef0123456789"),
            concat!("xoxp", "-1234567890-1234567890-1234567890-abcdef1234"),
            concat!("xoxr", "-123456789012-abcdef0123456789"),
            concat!("xoxs", "-123456789012-abcdef0123456789"),
            concat!("sk-", "ant-api03-abcdefghijklmnopqrstuvwxyz0123456789_-ABCD"),
            concat!("sk-", "proj-abcdefghijklmnopqrstuvwxyz0123456789_-ABCD"),
            concat!("Authorization: Bearer sk-", "1234567890abcdefghij"),
            concat!("STRIPE_KEY=sk_", "live_51H1234567890abcdefghijklm"),
            concat!("rk_", "live_51H1234567890abcdefghijklm"),
            concat!("glpat", "-AbCdEfGhIjKlMnOpQrSt"),
            concat!("//registry.npmjs.org/:_authToken=npm", "_1234567890abcdefghijklmnopqrstuvwxyz"),
            concat!("https://maps.googleapis.com/maps/api/js?key=AI", "zaSyDaGmWKa4JsXZ-HjGw7ISLn_3namBGqeQe&v=1"),
            concat!("AI", "zaSyDaGmWKa4JsXZ-HjGw7ISLn_3namBGqeQ-"),
            concat!("AI", "zaSyDaGmWKa4JsXZ-HjGw7ISLn_3namBGqeQ_"),
        ];
        for sample in secrets {
            assert!(looks_like_secret(sample), "expected secret match for: {sample}");
        }
        assert!(!looks_like_secret(include_str!("ignore.rs")));
    }

    #[test]
    fn built_in_secret_detector_avoids_false_positives_on_benign_text() {
        let benign = [
            "",
            "Hello world! Just a normal sentence copied from an email.",
            "https://github.com/microck/clept/pull/42?tab=readme",
            "550e8400-e29b-41d4-a716-446655440000",
            "9c3b8ef1234567890abcdef1234567890abcdef1",
            "-----BEGIN PUBLIC KEY-----\nMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8A",
            "-----BEGIN CERTIFICATE-----\nMIIDXTCCAkWgAwIBAgIJAL",
            "const name = 'npm_config_registry_override_value';",
            "npm_package_dependencies_react_dom_server_18",
            concat!("pnpm", "_1234567890abcdefghijklmnopqrstuvwxyz"),
            concat!("task-", "1234567890abcdefghij"),
            "sk-button-primary-large-disabled-variant",
            "sk-short12345",
            concat!("sk_", "test_51H1234567890abcdefghijklm"),
            concat!("pk_", "live_51H1234567890abcdefghijklm"),
            concat!("mask_", "live_51H1234567890abcdefghijklm"),
            "ghp_example_placeholder",
            "github_pat_short",
            concat!("MYAK", "IAIOSFODNN7EXAMPLE"),
            concat!("AK", "IAIOSFODNN7EXAMPLEEXTRA"),
            "AKIA12345",
            "AIzaTooShort12345",
            concat!("AI", "zaSyDaGmWKa4JsXZ-HjGw7ISLn_3namBGqeQeEXTRA"),
            "xoxb-short",
            "glpat-short",
            r#"fn main() { println!("hello"); }"#,
        ];
        for sample in benign {
            assert!(!looks_like_secret(sample), "unexpected false positive for: {sample}");
        }
    }

    #[test]
    fn custom_regex_and_validation_work() {
        assert!(validate_regex(r"^OTP:\s*\d{6}$").is_ok());
        assert!(validate_regex(r"(?i)secret_token=[a-z0-9]+").is_ok());
        assert!(validate_regex("[unclosed").is_err());
        assert!(validate_regex("(unbalanced").is_err());
        assert!(CompiledIgnore::compile(false, &["[unclosed".into()]).is_err());

        let matcher = CompiledIgnore::compile(false, &["".into(), r"^OTP:\s*\d{6}$".into(), r"(?i)confidential".into()]).unwrap();
        assert!(matcher.is_active());
        assert!(matcher.ignores_text("OTP: 482910"));
        assert!(matcher.ignores_text("This memo is CONFIDENTIAL."));
        assert!(!matcher.ignores_text("Regular clipboard item"));
        // Built-in secret detector stays off when skip_secrets is false.
        assert!(!matcher.ignores_text(SAMPLE_AWS));
    }

    #[test]
    fn ignores_clip_checks_full_text_past_4kb_and_skips_non_text_clips() {
        let matcher = CompiledIgnore::compile(true, &[r"INTERNAL_TOKEN_\d+".into()]).unwrap();

        let padded_secret = format!("{}\n{SAMPLE_AWS}", "a".repeat(Clip::TEXT_MAX + 512));
        assert!(matcher.ignores_clip(&text_clip(&padded_secret)));

        let padded_regex = format!("{}INTERNAL_TOKEN_99", "b".repeat(Clip::TEXT_MAX + 512));
        assert!(matcher.ignores_clip(&text_clip(&padded_regex)));

        let padded_benign = "c".repeat(Clip::TEXT_MAX + 512);
        assert!(!matcher.ignores_clip(&text_clip(&padded_benign)));

        let image = Clip {
            kind: Kind::Image,
            size: (1, 1),
            text: SAMPLE_AWS.into(),
            formats: vec![(PNG.into(), SAMPLE_AWS.as_bytes().to_vec())],
        };
        assert!(!matcher.ignores_clip(&image));

        let files = Clip {
            kind: Kind::Files,
            size: (1, 0),
            text: SAMPLE_AWS.into(),
            formats: vec![(FILES.into(), format!("/tmp/{SAMPLE_AWS}").into_bytes())],
        };
        assert!(!matcher.ignores_clip(&files));

        let from_settings = CompiledIgnore::from_settings(&Settings {
            skip_secrets: true,
            ignore_regex: vec![r"^SECRET_".into()],
            ..Settings::default()
        });
        assert!(from_settings.ignores_clip(&text_clip("SECRET_42")));
        assert!(from_settings.ignores_clip(&text_clip(SAMPLE_AWS)));
        assert!(!from_settings.ignores_clip(&text_clip("ordinary text")));

        let inactive = CompiledIgnore::default();
        assert!(!inactive.is_active());
        assert!(!inactive.ignores_clip(&text_clip(SAMPLE_AWS)));
    }
}
