#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Accepted,
    Retry,
    Fatal,
}

pub struct Reply {
    pub verdict: Verdict,
    pub description: String,
}

impl Reply {
    pub fn classify(reply: Option<&[u8]>) -> Self {
        let Some(reply) = reply else {
            return Self {
                verdict: Verdict::Fatal,
                description: "Missing or oversized native string".into(),
            };
        };
        let Some(text) = std::str::from_utf8(reply)
            .ok()
            .filter(|text| !text.contains('\0'))
        else {
            return Self {
                verdict: Verdict::Fatal,
                description: format!("Nontext reply {} bytes", reply.len()),
            };
        };
        let contains = |word| {
            text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|token| token == word)
        };
        let (verdict, observed) = if contains("BufferFull") {
            (Verdict::Retry, Some("BufferFull"))
        } else if contains("Pending") {
            (Verdict::Retry, Some("Pending"))
        } else if text.trim() == "Full" {
            (Verdict::Retry, Some("Full"))
        } else if contains("Error") || contains("Failed") || contains("Invalid") {
            (
                Verdict::Fatal,
                ["Error", "Failed", "Invalid"]
                    .into_iter()
                    .find(|word| contains(word)),
            )
        } else if contains("Ok") {
            (Verdict::Accepted, Some("Ok"))
        } else {
            (Verdict::Fatal, None)
        };
        let description = match observed {
            Some(status) if text == status => status.to_owned(),
            Some(status) => format!("{status} within {} byte reply", reply.len()),
            None if text.is_empty() => "Empty native string".to_owned(),
            None => format!("Unrecognized reply {} bytes", reply.len()),
        };
        Self {
            verdict,
            description,
        }
    }

    pub fn status(&self) -> &'static str {
        match self.verdict {
            Verdict::Accepted => "accepted",
            Verdict::Retry => "retry",
            Verdict::Fatal => "rejected",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrapped_results_are_recognized_and_untrusted_output_is_redacted() {
        for (text, expected) in [
            ("Ok", Verdict::Accepted),
            ("{\"status\":\"Ok\"}", Verdict::Accepted),
            ("{\"status\":\"BufferFull\"}", Verdict::Retry),
            ("Pending upstream", Verdict::Retry),
            ("NotOk", Verdict::Fatal),
            ("Error previous Ok", Verdict::Fatal),
            ("http://private.local/?token=credential", Verdict::Fatal),
        ] {
            let reply = Reply::classify(Some(text.as_bytes()));
            assert!(reply.verdict == expected);
            assert!(!reply.description.contains("credential"));
        }
        assert_eq!(Reply::classify(Some(b"")).status(), "rejected");
    }
}
