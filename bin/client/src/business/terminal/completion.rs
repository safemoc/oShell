//! Tracks only plain, append-at-cursor input at an explicit Bash prompt.
const MAX_PREFIX: usize = 256;

#[derive(Debug, Default)]
pub(super) struct Line {
    // None means we cannot verify the editable input line.
    prefix: Option<String>,
    pub(super) choice: Option<usize>,
    hidden: bool,
}

impl Line {
    pub(super) fn prompt(&mut self) {
        self.prefix = Some(String::new());
        self.choice = None;
        self.hidden = false;
    }

    pub(super) fn reset(&mut self) {
        self.prefix = None;
        self.choice = None;
    }

    pub(super) fn wrote(&mut self, bytes: &[u8]) {
        let Some(prefix) = &mut self.prefix else {
            return;
        };
        if !bytes.is_empty() {
            self.choice = None;
            self.hidden = false;
        }
        match bytes {
            [] => {}
            [8 | 127] => {
                prefix.pop();
            }
            bytes
                if bytes.iter().all(|&b| (b' '..=b'~').contains(&b))
                    && prefix.len().saturating_add(bytes.len()) <= MAX_PREFIX =>
            {
                prefix.push_str(std::str::from_utf8(bytes).expect("printable ASCII"));
            }
            _ => self.reset(),
        }
    }

    pub(super) fn entered(&self) -> Option<&str> {
        self.prefix.as_deref()
    }

    pub(super) fn hide(&mut self) {
        self.hidden = true;
        self.choice = None;
    }
    pub(super) fn move_choice(&mut self, delta: i8, count: usize) {
        if count > 0 {
            self.choice = Some(match self.choice {
                None => 0,
                Some(current) if delta < 0 => (current.min(count - 1) + count - 1) % count,
                Some(current) => (current.min(count - 1) + 1) % count,
            });
        }
    }

    pub(super) fn query(&self) -> Option<&str> {
        if self.hidden {
            return None;
        }
        self.prefix
            .as_deref()
            .filter(|p| p.len() >= 2 && !p.starts_with(' '))
    }

    pub(super) fn suffix(&self, command: &str) -> Option<Vec<u8>> {
        let suffix = command.strip_prefix(self.query()?)?;
        if !suffix.is_empty()
            && command.len() <= MAX_PREFIX
            && command.bytes().all(|b| (b' '..=b'~').contains(&b))
            && !command.contains("{{")
        {
            Some(suffix.as_bytes().to_vec())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Line;

    #[test]
    fn tracks_suffix_only_at_a_prompt() {
        let mut line = Line::default();
        line.wrote(b"do");
        assert!(line.query().is_none());
        line.prompt();
        line.wrote(b"dop");
        line.wrote(&[127]);
        assert_eq!(line.suffix("docker ps -a"), Some(b"cker ps -a".to_vec()));
        line.wrote(b"\r");
        line.wrote(b"secret");
        assert!(line.query().is_none());
    }

    #[test]
    fn navigation_wraps_and_escape_hides_until_new_input() {
        let mut line = Line::default();
        line.prompt();
        line.wrote(b"docker image ");
        assert_eq!(line.choice, None);
        line.move_choice(1, 4);
        assert_eq!(line.choice, Some(0));
        line.move_choice(-1, 4);
        assert_eq!(line.choice, Some(3));
        line.move_choice(1, 4);
        assert_eq!(line.choice, Some(0));
        line.hide();
        assert!(line.query().is_none());
        line.wrote(b"l");
        assert_eq!(line.query(), Some("docker image l"));
    }

    #[test]
    fn controls_and_unfilled_variables_are_not_inserted() {
        let mut line = Line::default();
        line.prompt();
        line.wrote(b"doc");
        assert!(line.suffix("docker logs {{container}}").is_none());
        assert!(line.suffix("docker ps\n").is_none());
        assert!(line.suffix("docker ps\u{1b}").is_none());
        line.wrote(b"\x1b[D");
        assert!(line.query().is_none());
    }
}
