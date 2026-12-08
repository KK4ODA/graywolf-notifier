//! Which arrivals sound the alert, and the bookkeeping that makes each one sound once.

use std::collections::{HashSet, VecDeque};

use crate::Message;

/// What the operator asked to be alerted to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchRules {
    /// Direct messages to the station's callsign.
    pub direct: bool,
    /// The stations whose direct messages alert, upper case; empty is every station. An entry
    /// without an SSID covers every SSID of its callsign (ND1J covers ND1J-7), one with an SSID
    /// only itself.
    pub direct_from: Vec<String>,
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
        self.covers(&m.thread_kind, &m.thread_key)
    }

    /// Whether new messages in a conversation alert: a direct one is keyed by the other station's
    /// callsign, a group one by its label.
    #[must_use]
    pub fn covers(&self, thread_kind: &str, thread_key: &str) -> bool {
        match thread_kind {
            "dm" => {
                self.direct
                    && (self.direct_from.is_empty()
                        || self.direct_from.iter().any(|s| same_station(s, thread_key)))
            }
            "tactical" => self.groups.iter().any(|g| g.eq_ignore_ascii_case(thread_key)),
            _ => false,
        }
    }
}

/// Whether a listed station covers a callsign: the same callsign and SSID, or, for an entry
/// without an SSID, the same callsign with any SSID.
fn same_station(listed: &str, call: &str) -> bool {
    if listed.eq_ignore_ascii_case(call) {
        return true;
    }
    !listed.contains('-')
        && call.split_once('-').is_some_and(|(base, _)| base.eq_ignore_ascii_case(listed))
}

/// A station's callsign as APRS writes it: upper case, one to six letters and digits, and an
/// SSID of one or two after a dash if there is one.
///
/// # Errors
/// Says why the text is not a callsign.
pub fn station(call: &str) -> Result<String, String> {
    let call = call.trim().to_ascii_uppercase();
    let plain = |s: &str, max: usize| {
        !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    };
    let ok = match call.split_once('-') {
        Some((base, ssid)) => plain(base, 6) && plain(ssid, 2),
        None => plain(&call, 6),
    };
    if ok {
        Ok(call)
    } else if call.is_empty() {
        Err("a callsign is needed".into())
    } else {
        Err(format!("{call} is not a callsign: up to six letters and digits, and an SSID after a dash"))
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
        let rules = WatchRules { direct: true, direct_from: vec![], groups: vec!["AMIGOS".into()] };
        assert!(rules.alerts_for(&message("in", "dm", "W4TGA")));
        assert!(rules.alerts_for(&message("in", "tactical", "amigos")));
        assert!(!rules.alerts_for(&message("in", "tactical", "NET")));
        assert!(!rules.alerts_for(&message("out", "dm", "W4TGA")));
        let mut ack = message("in", "dm", "W4TGA");
        ack.is_ack = true;
        assert!(!rules.alerts_for(&ack));
        let quiet = WatchRules { direct: false, direct_from: vec![], groups: vec![] };
        assert!(!quiet.alerts_for(&message("in", "dm", "W4TGA")));
    }

    #[test]
    fn a_station_list_narrows_direct_messages() {
        let rules = WatchRules {
            direct: true,
            direct_from: vec!["ND1J".into(), "WC4Y-7".into()],
            groups: vec!["AMIGOS".into()],
        };
        assert!(rules.alerts_for(&message("in", "dm", "ND1J")));
        assert!(rules.alerts_for(&message("in", "dm", "nd1j-9")), "no SSID listed: every SSID");
        assert!(rules.alerts_for(&message("in", "dm", "WC4Y-7")));
        assert!(!rules.alerts_for(&message("in", "dm", "WC4Y")), "an SSID listed: only that one");
        assert!(!rules.alerts_for(&message("in", "dm", "WC4Y-9")));
        assert!(!rules.alerts_for(&message("in", "dm", "W4TGA")));
        assert!(!rules.alerts_for(&message("in", "dm", "ND1JX")));
        assert!(rules.alerts_for(&message("in", "tactical", "AMIGOS")), "groups are not narrowed");
        let off = WatchRules { direct: false, ..rules };
        assert!(!off.alerts_for(&message("in", "dm", "ND1J")));
    }

    #[test]
    fn stations_are_callsigns() {
        assert_eq!(station(" nd1j ").unwrap(), "ND1J");
        assert_eq!(station("wc4y-7").unwrap(), "WC4Y-7");
        assert!(station("").is_err());
        assert!(station("AMIGOS-NET").is_err());
        assert!(station("TOOLONG1").is_err());
        assert!(station("N1-ABC").is_err());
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
