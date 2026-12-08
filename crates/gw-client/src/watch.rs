//! Which arrivals sound the alert, and the bookkeeping that makes each one sound once.

use std::collections::{HashSet, VecDeque};

use crate::Message;

/// What the operator asked to be alerted to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchRules {
    /// Direct messages to the station's callsign.
    pub direct: bool,
    /// Group labels, upper case.
    pub groups: Vec<String>,
}

impl WatchRules {
    /// Whether a message calls for the alert. Graywolf itself keeps only messages to the
    /// station's callsign and to its enabled group labels, so those are all that can arrive.
    /// Acknowledgements and bulletins never alert.
    #[must_use]
    pub fn alerts_for(&self, m: &Message) -> bool {
        if m.direction != "in" || m.is_ack || m.is_bulletin {
            return false;
        }
        match m.thread_kind.as_str() {
            "dm" => self.direct,
            "tactical" => self.groups.iter().any(|g| g.eq_ignore_ascii_case(&m.thread_key)),
            _ => false,
        }
    }
}

/// A group label or callsign as APRS writes an addressee: upper case, and Graywolf's own pattern
/// (a callsign with an SSID, or one to nine of A–Z, 0–9 and `-`).
///
/// # Errors
/// Says why the label cannot be an APRS addressee.
pub fn addressee(label: &str) -> Result<String, String> {
    let label = label.trim().to_ascii_uppercase();
    if label.is_empty() {
        return Err("a group label or callsign is needed".into());
    }
    let plain = |s: &str, max: usize| {
        !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    };
    let callsign = match label.split_once('-') {
        Some((call, ssid)) => plain(call, 6) && plain(ssid, 2),
        None => false,
    };
    let tactical = label.len() <= 9
        && label.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-');
    if callsign || tactical {
        Ok(label)
    } else {
        Err(format!("{label} is not an APRS addressee: up to nine letters, digits and dashes"))
    }
}

/// Remembers the messages already alerted, so one that comes on the stream and again when the
/// list is read after a reconnect sounds once. Holds the last `capacity` ids.
#[derive(Debug)]
pub struct Seen {
    ids: HashSet<u64>,
    order: VecDeque<u64>,
    capacity: usize,
}

impl Seen {
    /// Remembers up to `capacity` ids.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self { ids: HashSet::new(), order: VecDeque::new(), capacity: capacity.max(1) }
    }

    /// Notes an id; true the first time it is seen.
    pub fn first(&mut self, id: u64) -> bool {
        if !self.ids.insert(id) {
            return false;
        }
        self.order.push_back(id);
        if self.order.len() > self.capacity {
            if let Some(old) = self.order.pop_front() {
                self.ids.remove(&old);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(direction: &str, kind: &str, key: &str) -> Message {
        serde_json::from_value(serde_json::json!({
            "id": 1, "direction": direction, "created_at": "2026-12-08T14:00:00.123456789Z",
            "thread_kind": kind, "thread_key": key, "text": "hi",
        }))
        .unwrap()
    }

    #[test]
    fn alerts_follow_the_rules() {
        let rules = WatchRules { direct: true, groups: vec!["AMIGOS".into()] };
        assert!(rules.alerts_for(&message("in", "dm", "W4TGA")));
        assert!(rules.alerts_for(&message("in", "tactical", "amigos")));
        assert!(!rules.alerts_for(&message("in", "tactical", "NET")));
        assert!(!rules.alerts_for(&message("out", "dm", "W4TGA")));
        let mut ack = message("in", "dm", "W4TGA");
        ack.is_ack = true;
        assert!(!rules.alerts_for(&ack));
        let quiet = WatchRules { direct: false, groups: vec![] };
        assert!(!quiet.alerts_for(&message("in", "dm", "W4TGA")));
    }

    #[test]
    fn addressees_follow_graywolfs_pattern() {
        assert_eq!(addressee(" amigos ").unwrap(), "AMIGOS");
        assert_eq!(addressee("kk4oda-10").unwrap(), "KK4ODA-10");
        assert_eq!(addressee("ARES-NET").unwrap(), "ARES-NET");
        assert!(addressee("").is_err());
        assert!(addressee("TOOLONGNAME").is_err());
        assert!(addressee("A B").is_err());
    }

    #[test]
    fn each_id_alerts_once_within_the_memory() {
        let mut seen = Seen::new(2);
        assert!(seen.first(1));
        assert!(!seen.first(1));
        assert!(seen.first(2));
        assert!(seen.first(3));
        assert!(seen.first(1), "1 was forgotten when 3 came");
    }
}
