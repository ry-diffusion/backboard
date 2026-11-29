//! Instant, offline triage of a pasted message. Claude refines it later when asked.

#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub title: String,
    pub project: Option<String>,
    pub requester: Option<String>,
    pub urgent: bool,
    pub eta_minutes: Option<i64>,
    /// Only @mentions, no words: someone pinged without saying why.
    pub ping_only: bool,
}

const URGENT: [&str; 18] = [
    "caiu", "fora do ar", "urgente", "parou", "quebrou", "down", "outage", "broken", "erro 500",
    "error 500", "não funciona", "nao funciona", "not working", "nada ainda", "cadê", "cade",
    "urgent", "blocked",
];

/// Words that look like "Name:" but are labels.
const NOT_NAMES: [&str; 12] = ["eta", "obs", "ps", "nota", "todo", "bug", "erro", "error", "urgente", "pendente", "http", "https"];

pub fn parse(text: &str, projects: &[String]) -> Parsed {
    let mut s = text.trim();
    // "[27/11/2026, 23:15:02] Name: message" as chat apps copy it.
    if s.starts_with('[') {
        if let Some(i) = s.find("] ") {
            s = s[i + 2..].trim_start();
        }
    }
    let mut requester = None;
    if let Some((name, rest)) = s.split_once(':') {
        let name = name.trim();
        let words = name.split_whitespace().count();
        let looks_like_name = (1..=4).contains(&words)
            && name.len() <= 40
            && name.chars().next().is_some_and(|c| c.is_alphabetic() && c.is_uppercase())
            && !name.chars().any(|c| c.is_ascii_digit() || c == '/')
            && !NOT_NAMES.contains(&name.to_lowercase().as_str());
        if looks_like_name && !rest.trim().is_empty() {
            requester = Some(name.to_string());
            s = rest.trim();
        }
    }

    let body: String = s.split_whitespace().filter(|w| !w.starts_with('@')).collect::<Vec<_>>().join(" ");
    let ping_only = body.chars().all(|c| !c.is_alphanumeric());
    let lower = body.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric() && c != '-').filter(|w| !w.is_empty()).collect();

    let mut known: Vec<&str> = projects.iter().map(String::as_str).filter(|p| !p.trim().is_empty()).collect();
    known.sort_by_key(|p| std::cmp::Reverse(p.len()));
    let project = known
        .into_iter()
        .find(|p| {
            let pl = p.to_lowercase();
            if pl.contains(char::is_whitespace) || pl.contains('-') {
                lower.contains(&pl)
            } else {
                words.contains(&pl.as_str())
            }
        })
        .map(str::to_string);

    Parsed {
        title: if ping_only { String::new() } else { title_of(&body) },
        project,
        requester,
        urgent: URGENT.iter().any(|k| lower.contains(k)),
        eta_minutes: eta_of(&lower),
        ping_only,
    }
}

fn title_of(body: &str) -> String {
    const MAX: usize = 80;
    let first = body.split(['\n', '.', '!', '?']).map(str::trim).find(|l| !l.is_empty()).unwrap_or(body).trim();
    if first.chars().count() <= MAX {
        return first.to_string();
    }
    let cut: String = first.chars().take(MAX - 1).collect();
    format!("{}…", cut.trim_end())
}

/// "ETA <= 5 min", "eta 10min", "em 2 horas", "daqui 30 min".
fn eta_of(lower: &str) -> Option<i64> {
    let toks: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    for (i, t) in toks.iter().enumerate() {
        let needs_unit = match *t {
            "eta" => false,
            "em" | "daqui" | "in" => true,
            _ => continue,
        };
        for j in i + 1..(i + 4).min(toks.len()) {
            let digits: String = toks[j].chars().take_while(|c| c.is_ascii_digit()).collect();
            let Ok(n) = digits.parse::<i64>() else { continue };
            let suffix = &toks[j][digits.len()..];
            let unit = if suffix.is_empty() { toks.get(j + 1).copied().unwrap_or("") } else { suffix };
            let mult = match unit {
                u if u.starts_with('h') => Some(60),
                u if u.starts_with("min") || u == "m" => Some(1),
                _ if !needs_unit => Some(1),
                _ => None,
            };
            if let Some(m) = mult {
                return Some(n * m);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> Vec<String> {
        ["API", "Billing", "Data", "Data Pipeline", "Infra"].into_iter().map(str::to_string).collect()
    }

    #[test]
    fn chat_line_with_requester_project_and_urgency() {
        let p = parse("[27/11/2026, 23:15:02] Alex Rivera: Billing webhooks are down again", &known());
        assert_eq!(p.requester.as_deref(), Some("Alex Rivera"));
        assert_eq!(p.project.as_deref(), Some("Billing"));
        assert!(p.urgent);
        assert_eq!(p.title, "Billing webhooks are down again");
    }

    #[test]
    fn bare_ping_is_detected() {
        let p = parse("@9930434158676 @207073342156809 ?", &known());
        assert!(p.ping_only);
        assert_eq!(p.title, "");
    }

    #[test]
    fn eta_promises() {
        let k = known();
        assert_eq!(parse("deploying fix, ETA <= 5 min", &k).eta_minutes, Some(5));
        assert_eq!(parse("fica pronto em 2 horas", &k).eta_minutes, Some(120));
        assert_eq!(parse("eta 10min", &k).eta_minutes, Some(10));
        assert_eq!(parse("in 3 different places", &k).eta_minutes, None);
    }

    #[test]
    fn labels_are_not_requesters_and_longer_projects_win() {
        let p = parse("Todo: fix the query in Data Pipeline", &known());
        assert_eq!(p.requester, None);
        assert_eq!(p.project.as_deref(), Some("Data Pipeline"));
        assert!(!p.urgent);
    }

    #[test]
    fn long_titles_are_cut() {
        let p = parse(&"a".repeat(200), &known());
        assert_eq!(p.title.chars().count(), 80);
        assert!(p.title.ends_with('…'));
    }
}
