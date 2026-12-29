//! Tracks only plain, append-at-cursor input at an explicit Bash prompt.
const MAX_PREFIX: usize = 256;
pub(super) const VISIBLE_ROWS: usize = 5;

#[derive(Debug, Default)]
pub(super) struct Line {
    // None means we cannot verify the editable input line.
    prefix: Option<String>,
    submitted: Option<String>,
    first_visible: usize,
    pub(super) choice: Option<usize>,
    hidden: bool,
}

impl Line {
    pub(super) fn prompt(&mut self) {
        self.prefix = Some(String::new());
        self.submitted = None;
        self.first_visible = 0;
        self.choice = None;
        self.hidden = false;
    }

    pub(super) fn reset(&mut self) {
        self.prefix = None;
        self.submitted = None;
        self.first_visible = 0;
        self.choice = None;
    }

    pub(super) fn wrote(&mut self, bytes: &[u8]) {
        if matches!(bytes, [b'\r' | b'\n']) {
            // The Enter key is not proof that Bash executed the command. Only
            // its authenticated pre-execution marker commits the submitted line.
            self.submitted = self.prefix.take().filter(|s| !s.trim().is_empty());
            self.choice = None;
            self.first_visible = 0;
            return;
        }
        let Some(prefix) = &mut self.prefix else {
            if !bytes.is_empty() {
                self.submitted = None;
            }
            return;
        };
        if !bytes.is_empty() {
            self.choice = None;
            self.hidden = false;
            self.first_visible = 0;
        }
        let input = bytes
            .strip_prefix(b"\x1b[200~")
            .and_then(|value| value.strip_suffix(b"\x1b[201~"))
            .unwrap_or(bytes);
        match input {
            [] => {}
            [8 | 127] if input == bytes => {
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

    pub(super) fn executed(&mut self) -> Option<String> {
        let previous = self.submitted.take();
        self.reset();
        previous
    }

    pub(super) fn entered(&self) -> Option<&str> {
        self.prefix.as_deref()
    }

    pub(super) fn hide(&mut self) {
        self.hidden = true;
        self.choice = None;
    }
    pub(super) fn visible_start(&self, count: usize) -> usize {
        self.first_visible.min(count.saturating_sub(VISIBLE_ROWS))
    }

    pub(super) fn move_choice(&mut self, delta: i8, count: usize) {
        if count == 0 {
            return;
        }
        let first = self.visible_start(count);
        let current = match self.choice {
            None if delta < 0 => {
                if first == 0 {
                    count - 1
                } else {
                    first - 1
                }
            }
            None => first,
            Some(current) if delta < 0 => (current.min(count - 1) + count - 1) % count,
            Some(current) => (current.min(count - 1) + 1) % count,
        };
        self.choice = Some(current);
        self.first_visible = if current < first {
            current
        } else if current >= first + VISIBLE_ROWS {
            current + 1 - VISIBLE_ROWS
        } else {
            first
        };
    }

    pub(super) fn scroll_choices(&mut self, rows: i32, count: usize) {
        let first = self.visible_start(count);
        self.first_visible = first
            .saturating_add_signed(rows as isize)
            .min(count.saturating_sub(VISIBLE_ROWS));
        if self
            .choice
            .is_some_and(|i| i < self.first_visible || i >= self.first_visible + VISIBLE_ROWS)
        {
            self.choice = None;
        }
    }

    pub(super) fn query(&self) -> Option<&str> {
        if self.hidden {
            return None;
        }
        self.prefix
            .as_deref()
            .filter(|p| !p.is_empty() && !p.starts_with(' '))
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
    fn enter_is_committed_only_after_shell_reports_execution() {
        let mut line = Line::default();
        line.prompt();
        line.wrote(b"ls");
        line.wrote(b"\r");
        assert!(line.query().is_none());
        assert_eq!(line.executed().as_deref(), Some("ls"));
        assert!(line.executed().is_none());
        line.prompt();
        line.wrote(b"echo '");
        line.wrote(b"\r");
        // A new prompt without execution discards incomplete/aborted input.
        line.prompt();
        assert!(line.executed().is_none());
        line.prompt();
        line.wrote(b"l");
        assert_eq!(line.query(), Some("l"));
    }

    #[test]
    fn five_visible_rows_navigate_and_scroll_all_ten_candidates() {
        let mut line = Line::default();
        line.prompt();
        line.wrote(b"d");
        for i in 0..10 {
            line.move_choice(1, 10);
            assert_eq!(line.choice, Some(i));
            let start = line.visible_start(10);
            assert!(i >= start && i < start + super::VISIBLE_ROWS);
        }
        assert_eq!(line.visible_start(10), 5);
        line.move_choice(1, 10);
        assert_eq!((line.choice, line.visible_start(10)), (Some(0), 0));
        line.move_choice(-1, 10);
        assert_eq!((line.choice, line.visible_start(10)), (Some(9), 5));
        line.scroll_choices(-3, 10);
        assert_eq!(line.visible_start(10), 2);
        assert_eq!(line.choice, None);
        line.scroll_choices(-90, 10);
        assert_eq!(line.visible_start(10), 0);
        line.scroll_choices(90, 10);
        assert_eq!(line.visible_start(10), 5);
        line.wrote(b"o");
        assert_eq!(line.visible_start(10), 0);
    }

    #[test]
    fn plain_bracketed_paste_is_still_tracked_as_prompt_input() {
        let mut line = Line::default();
        line.prompt();
        line.wrote(b"\x1b[200~docker logs my-container\x1b[201~");
        assert_eq!(line.entered(), Some("docker logs my-container"));
    }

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
