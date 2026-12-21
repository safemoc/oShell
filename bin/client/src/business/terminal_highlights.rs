use iced::Color;
use iced_term::{Highlight, HighlightMatch};
use regex_automata::{meta::Regex, util::syntax};
use serde::{Deserialize, Serialize};

pub(crate) const MAX_RULES: usize = 48;
pub(crate) const MAX_DOCUMENT: usize = 96 * 1024;
pub(crate) const SAMPLE: &str = "2026-12-17 09:45:00 INFO service ready\nERROR permission denied at 192.168.1.2\nWARNING timeout after 42 ms\nSUCCESS completed 12.5 MiB\nhttps://example.org/api status=503\nDEBUG latency=180 ms; listening on port 8080\n09:46:00 mac=02:00:5e:10:00:00 mail=ops@example.org\nrequest=550e8400-e29b-41d4-a716-446655440000 throughput=28 MiB/s";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Scope {
    #[default]
    All,
    Local,
    Remote,
}

impl Scope {
    pub(crate) const ALL: [Self; 3] = [Self::All, Self::Local, Self::Remote];

    fn includes(self, remote: bool) -> bool {
        matches!(self, Self::All) || remote == matches!(self, Self::Remote)
    }
}

impl std::fmt::Display for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&crate::i18n::localize(match self {
            Self::All => "所有终端",
            Self::Local => "本地终端",
            Self::Remote => "远程 SSH",
        }))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    #[default]
    Regex,
    Literal,
}

impl Kind {
    pub(crate) const ALL: [Self; 2] = [Self::Regex, Self::Literal];
}

impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&crate::i18n::localize(match self {
            Self::Regex => "正则",
            Self::Literal => "普通文本",
        }))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Coverage {
    #[default]
    Match,
    Line,
}

impl Coverage {
    pub(crate) const ALL: [Self; 2] = [Self::Match, Self::Line];
}

impl std::fmt::Display for Coverage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&crate::i18n::localize(match self {
            Self::Match => "匹配文字",
            Self::Line => "整行",
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) preset: Option<String>,
    pub(crate) name: String,
    pub(crate) pattern: String,
    pub(crate) kind: Kind,
    pub(crate) coverage: Coverage,
    pub(crate) scope: Scope,
    pub(crate) priority: String,
    pub(crate) foreground: String,
    pub(crate) background: String,
    pub(crate) enabled: bool,
    pub(crate) case_sensitive: bool,
    pub(crate) bold: bool,
    pub(crate) underline: bool,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            preset: None,
            name: "新建规则".into(),
            pattern: "ERROR".into(),
            kind: Kind::Regex,
            coverage: Coverage::Match,
            scope: Scope::All,
            priority: "0".into(),
            foreground: "#E06C75".into(),
            background: String::new(),
            enabled: true,
            case_sensitive: false,
            bold: false,
            underline: false,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stored {
    pub(crate) rules: Vec<Rule>,
}

struct Compiled {
    re: Regex,
    scope: Scope,
    coverage: Coverage,
    priority: i16,
    style: Highlight,
}

#[derive(Default)]
pub(crate) struct Plan(Vec<Compiled>);

fn color(value: &str) -> Result<Option<Color>, &'static str> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    let hex = value
        .trim()
        .strip_prefix('#')
        .ok_or("颜色格式应为 #RRGGBB")?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("颜色格式应为 #RRGGBB");
    }
    let n = u32::from_str_radix(hex, 16).map_err(|_| "颜色格式应为 #RRGGBB")?;
    Ok(Some(Color::from_rgb8(
        (n >> 16) as u8,
        (n >> 8) as u8,
        n as u8,
    )))
}

fn compile(rule: &Rule) -> Result<Compiled, &'static str> {
    if rule.name.trim().is_empty() || rule.name.chars().count() > 64 {
        return Err("规则名称须为 1–64 字");
    }
    if rule.pattern.trim().is_empty() || rule.pattern.len() > 512 {
        return Err("匹配内容不能为空，最长 512 字节");
    }
    let pattern = if rule.kind == Kind::Literal {
        let mut out = String::new();
        for ch in rule.pattern.chars() {
            if r"\.+*?()|[]{}^$".contains(ch) {
                out.push('\\');
            }
            out.push(ch);
        }
        out
    } else {
        rule.pattern.clone()
    };
    let re = Regex::builder()
        .syntax(syntax::Config::new().case_insensitive(!rule.case_sensitive))
        .configure(
            Regex::config()
                .nfa_size_limit(Some(128 * 1024))
                .hybrid_cache_capacity(32 * 1024)
                .dfa_size_limit(Some(32 * 1024)),
        )
        .build(&pattern)
        .map_err(|_| "正则无效或超过复杂度限制")?;
    if re.is_match("") {
        return Err("规则不能匹配空字符串");
    }
    Ok(Compiled {
        re,
        scope: rule.scope,
        coverage: rule.coverage,
        priority: rule
            .priority
            .trim()
            .parse()
            .map_err(|_| "优先级须为整数（-32768 到 32767）")?,
        style: Highlight {
            foreground: color(&rule.foreground)?,
            background: color(&rule.background)?,
            bold: rule.bold,
            underline: rule.underline,
        },
    })
}

impl Plan {
    pub(crate) fn compile(rules: &[Rule]) -> Result<Self, String> {
        if rules.len() > MAX_RULES {
            return Err(format!("最多保存 {MAX_RULES} 条规则"));
        }
        let mut plan = Vec::new();
        for (index, rule) in rules.iter().enumerate() {
            let value = compile(rule).map_err(|error| format!("第 {} 条：{error}", index + 1))?;
            if rule.enabled {
                plan.push(value);
            }
        }
        plan.sort_by(|a, b| b.priority.cmp(&a.priority));
        Ok(Self(plan))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn spans(&self, line: &str, remote: bool) -> Vec<HighlightMatch> {
        if line.trim().is_empty() || line.len() > 8192 || self.is_empty() {
            return Vec::new();
        }
        // Fill only previously unclaimed bytes; higher priority wins and list order breaks ties.
        let mut styles = vec![None; line.len()];
        for (index, rule) in self
            .0
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.scope.includes(remote))
        {
            if rule.coverage == Coverage::Line && rule.re.is_match(line) {
                for style in &mut styles {
                    style.get_or_insert(index);
                }
                break;
            }
            for hit in rule.re.find_iter(line).take(256) {
                if !line.is_char_boundary(hit.start()) || !line.is_char_boundary(hit.end()) {
                    continue;
                }
                for style in &mut styles[hit.start()..hit.end()] {
                    style.get_or_insert(index);
                }
            }
        }
        let mut spans = Vec::new();
        let mut start = 0;
        while start < styles.len() {
            let owner = styles[start];
            let mut end = start + 1;
            while end < styles.len() && styles[end] == owner {
                end += 1;
            }
            if let Some(index) = owner {
                spans.push(HighlightMatch {
                    range: start..end,
                    style: self.0[index].style,
                });
            }
            start = end;
        }
        spans
    }
}

pub(crate) fn presets() -> Vec<Rule> {
    [
        (
            "error",
            "错误 / 严重故障",
            r"\b(?:error|fatal|panic|exception|failed)\b",
            "#E06C75",
            true,
        ),
        (
            "warning",
            "警告 / 风险",
            r"\b(?:warning|warn|deprecated|retrying)\b",
            "#E5C07B",
            true,
        ),
        (
            "success",
            "成功 / 完成",
            r"\b(?:success(?:ful(?:ly)?)?|passed|completed|done)\b",
            "#98C379",
            true,
        ),
        (
            "info",
            "INFO / NOTICE 日志",
            r"\b(?:info|notice)\b",
            "#61AFEF",
            false,
        ),
        (
            "debug",
            "DEBUG / TRACE 日志",
            r"\b(?:debug|trace|verbose)\b",
            "#9DA8BC",
            false,
        ),
        (
            "network-failure",
            "连接中断 / 拒绝访问",
            r"\b(?:connection (?:refused|reset)|permission denied|timed? ?out|unreachable)\b",
            "#E06C75",
            false,
        ),
        (
            "network-ready",
            "连接正常 / 服务就绪",
            r"\b(?:service ready|connected|listening|healthy)\b",
            "#98C379",
            false,
        ),
        (
            "http-error",
            "HTTP 4xx / 5xx 状态",
            r"\b(?:HTTP/\d(?:\.\d)?\s+|status[=: ]+)\b[45]\d\d\b",
            "#E06C75",
            true,
        ),
        (
            "url",
            "URL 链接",
            r#"https?://[^\s"'<>]+"#,
            "#61AFEF",
            false,
        ),
        (
            "ipv4",
            "IPv4 地址",
            r"\b(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(?:\.(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}\b",
            "#56B6C2",
            false,
        ),
        (
            "mac",
            "MAC 地址",
            r"\b(?:[0-9a-f]{2}(?::[0-9a-f]{2}){5}|[0-9a-f]{2}(?:-[0-9a-f]{2}){5})\b",
            "#56B6C2",
            false,
        ),
        (
            "email",
            "电子邮箱",
            r"\b[a-z0-9_%+.-]+@[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,24}\b",
            "#61AFEF",
            false,
        ),
        (
            "datetime",
            "日期 YYYY-MM-DD",
            r"\b\d{4}-(?:0[1-9]|1[0-2])-(?:0[1-9]|[12][0-9]|3[01])(?:\b|T)",
            "#9DA8BC",
            false,
        ),
        (
            "time",
            "时间 HH:MM:SS",
            r"\b(?:[01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]\b",
            "#9DA8BC",
            false,
        ),
        (
            "uuid",
            "UUID 标识",
            r"\b[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}\b",
            "#56B6C2",
            false,
        ),
        (
            "duration",
            "耗时 / 延迟",
            r"\b\d+(?:\.\d+)?\s*(?:ns|us|µs|μs|ms|sec|min|s)\b",
            "#56B6C2",
            false,
        ),
        (
            "size",
            "容量 / 传输速率",
            r"\b\d+(?:\.\d+)?\s*(?:B|[KMGT]i?B)(?:/s|ps)?\b",
            "#56B6C2",
            false,
        ),
        (
            "percentage",
            "百分比",
            r"\b\d+(?:\.\d+)?%",
            "#E5C07B",
            false,
        ),
        ("ports", "端口", r"\bport[=: ]+\d{1,5}\b", "#61AFEF", false),
        (
            "exit",
            "退出码",
            r"\bexit(?: code)?[=: ]+[1-9]\d*\b",
            "#E06C75",
            true,
        ),
        (
            "change",
            "修改 / 跳过",
            r"\b(?:modified|changed|skipped|updated)\b",
            "#E5C07B",
            false,
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (id, name, pattern, fg, bold))| Rule {
        preset: Some(id.into()),
        name: name.into(),
        pattern: pattern.into(),
        foreground: fg.into(),
        priority: (-(i as i16)).to_string(),
        bold,
        ..Rule::default()
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_compile_and_classify_example_output() {
        let rules = presets();
        assert_eq!(rules.len(), 21);
        let plan = Plan::compile(&rules).unwrap();
        for line in SAMPLE.lines() {
            assert!(!plan.spans(line, false).is_empty(), "{line}");
        }
    }

    #[test]
    fn reference_presets_cover_addresses_ids_and_units() {
        let rules = presets();
        let samples = [
            ("mac", "02:00:5e:10:00:00"),
            ("email", "ops@example.org"),
            ("datetime", "2026-12-17"),
            ("time", "09:46:00"),
            ("uuid", "550e8400-e29b-41d4-a716-446655440000"),
            ("size", "28 MiB/s"),
            ("duration", "42 ms"),
        ];
        for (id, sample) in samples {
            let rule = rules
                .iter()
                .find(|rule| rule.preset.as_deref() == Some(id))
                .unwrap();
            let plan = Plan::compile(std::slice::from_ref(rule)).unwrap();
            assert_eq!(plan.spans(sample, true)[0].range, 0..sample.len(), "{id}");
        }
    }

    #[test]
    fn priority_scope_literal_and_unicode_boundaries() {
        let a = Rule {
            pattern: "故障 [IO]".into(),
            kind: Kind::Literal,
            scope: Scope::Remote,
            priority: "9".into(),
            ..Rule::default()
        };
        let b = Rule {
            pattern: "故障".into(),
            ..Rule::default()
        };
        let plan = Plan::compile(&[a, b]).unwrap();
        let line = "严重故障 [io]。";
        let remote = plan.spans(line, true);
        assert_eq!(&line[remote[0].range.clone()], "故障 [io]");
        let local = plan.spans(line, false);
        assert_eq!(&line[local[0].range.clone()], "故障");
    }
}
