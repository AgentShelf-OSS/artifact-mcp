//! Tidy up (ADR-0028): suggests artifacts that look finished. It only suggests. A person
//! archives them or keeps them.

use std::collections::{BTreeMap, HashMap};

use rusqlite::Connection;

use crate::{error::AppError, model::ArtifactId};

/// Days without a visit before an artifact that nobody opened is suggested.
const NEVER_OPENED_DAYS: i64 = 60;
/// Days without use before an artifact that somebody opened is suggested.
const UNUSED_DAYS: i64 = 180;
/// Days without use, for every member, before a batch counts as finished.
const BATCH_DAYS: i64 = 14;
/// Similar names from one publisher that make a batch.
const BATCH_SIZE: usize = 3;

/// `idle` counts from the last content change or recorded visit. Administrator visits are recorded
/// only since migration 46, so `recorded` says for how many days a missing visit means anything.
/// `protected` covers everything that shows an artifact is wanted, and a recent choice to keep it.
const FACTS_SQL: &str = "\
SELECT a.id, a.org, a.client_id, a.title, a.category,
  CAST(julianday('now') - julianday(MAX(
    COALESCE((SELECT MAX(r.created_at) FROM artifact_revisions r WHERE r.artifact_id = a.id),
      CASE a.revision WHEN 1 THEN a.created_at ELSE a.updated_at END),
    COALESCE((SELECT MAX(v.last_viewed_at) FROM artifact_views v WHERE v.artifact_id = a.id), ''),
    COALESCE(a.last_opened_at, ''))) AS INTEGER) AS idle,
  CAST(julianday('now') - (SELECT julianday(applied_at) FROM schema_migrations WHERE version = 46)
    AS INTEGER) AS recorded,
  a.last_opened_at IS NOT NULL
    OR EXISTS (SELECT 1 FROM artifact_views v WHERE v.artifact_id = a.id) AS opened,
  COALESCE(a.kept_at > datetime('now', '-180 days'), 0)
    OR EXISTS (SELECT 1 FROM reactions x WHERE x.artifact_id = a.id AND x.favorite = 1)
    OR EXISTS (SELECT 1 FROM artifact_shares x WHERE x.artifact_id = a.id AND x.revoked_at IS NULL
      AND (x.expires_at IS NULL OR datetime(x.expires_at) > datetime('now')))
    OR EXISTS (SELECT 1 FROM feedback x WHERE x.artifact_id = a.id)
    OR EXISTS (SELECT 1 FROM artifact_data_bindings x WHERE x.artifact_id = a.id)
    OR EXISTS (SELECT 1 FROM artifact_state x WHERE x.artifact_id = a.id)
    OR EXISTS (SELECT 1 FROM artifact_reminders x WHERE x.artifact_id = a.id AND x.state = 'armed')
    AS protected
FROM artifacts a WHERE a.archived_at IS NULL AND a.hidden = 0";

#[derive(Clone, Debug)]
struct Facts {
    id: ArtifactId,
    org: String,
    client_id: String,
    title: String,
    category: String,
    idle: i64,
    recorded: i64,
    opened: bool,
    protected: bool,
}

/// Every suggested artifact with the reason to show.
///
/// # Errors
/// [`AppError::Internal`] when the library cannot be read.
pub fn suggestions(conn: &Connection) -> Result<BTreeMap<ArtifactId, String>, AppError> {
    let failed = |error| crate::error::internal("read tidy facts", error);
    let mut statement = conn.prepare(FACTS_SQL).map_err(failed)?;
    let facts = statement
        .query_map([], |row| {
            Ok(Facts {
                id: ArtifactId(row.get("id")?),
                org: row.get("org")?,
                client_id: row.get("client_id")?,
                title: row.get("title")?,
                category: row.get("category")?,
                // A date that SQLite cannot read counts as in use.
                idle: row.get::<_, Option<i64>>("idle")?.unwrap_or(0),
                recorded: row.get::<_, Option<i64>>("recorded")?.unwrap_or(0),
                opened: row.get("opened")?,
                protected: row.get("protected")?,
            })
        })
        .map_err(failed)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(failed)?;
    Ok(suggest(&facts))
}

impl Facts {
    /// Days for which the lack of use is certain.
    fn unused(&self) -> i64 {
        self.idle.min(self.recorded)
    }
}

fn suggest(facts: &[Facts]) -> BTreeMap<ArtifactId, String> {
    // Protected artifacts still count here: one that is in use keeps its whole batch current.
    let mut batches: HashMap<(&str, &str, String), Vec<i64>> = HashMap::new();
    for item in facts {
        if let Some(name) = batch_name(&item.title) {
            batches
                .entry((&item.org, &item.client_id, name))
                .or_default()
                .push(item.unused());
        }
    }
    facts
        .iter()
        .filter(|item| !item.protected)
        .filter_map(|item| {
            let batch = batch_name(&item.title)
                .and_then(|name| batches.get(&(item.org.as_str(), item.client_id.as_str(), name)))
                .filter(|idle| idle.len() >= BATCH_SIZE)
                .and_then(|idle| Some((idle.len(), *idle.iter().min()?)))
                .filter(|(_, idle)| *idle >= BATCH_DAYS);
            let category = item.category.trim();
            let reason = if ["archive", "archived"]
                .iter()
                .any(|name| category.eq_ignore_ascii_case(name))
            {
                format!("Someone put it in the {category} category.")
            } else if !item.opened && item.unused() >= NEVER_OPENED_DAYS {
                format!("Nobody has opened it. Last changed {} days ago.", item.idle)
            } else if let Some((size, idle)) = batch {
                format!("One of {size} with similar names, all unused for {idle} days.")
            } else if item.unused() >= UNUSED_DAYS {
                format!("Unused for {} days.", item.unused())
            } else {
                return None;
            };
            Some((item.id.clone(), reason))
        })
        .collect()
}

/// The words that artifacts of one batch share: "Campaign D01 · Plumbers" and "Campaign D14 ·
/// Dentists" are both "campaign d". One word is too common to make a batch.
fn batch_name(title: &str) -> Option<String> {
    let lower = title.to_lowercase();
    let head = lower
        .split([':', '·', '—', '–', '|', '('])
        .map(|part| part.split(" - ").next().unwrap_or(part).trim())
        .find(|part| !part.is_empty())?;
    let words: Vec<String> = head
        .split(|character: char| !character.is_alphanumeric())
        .filter_map(|word| {
            let letters: String = word.chars().filter(|c| c.is_alphabetic()).collect();
            // "v2", "ep3" and "07" number a member of the batch. They do not name it.
            let number = letters.len() < word.len()
                && matches!(letters.as_str(), "" | "v" | "ep" | "part" | "no");
            (!number && !letters.is_empty()).then_some(letters)
        })
        .take(3)
        .collect();
    (words.len() >= 2).then(|| words.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, title: &str, idle: i64) -> Facts {
        Facts {
            id: ArtifactId::from(id),
            org: "acme".to_owned(),
            client_id: "publisher".to_owned(),
            title: title.to_owned(),
            category: String::new(),
            idle,
            recorded: 400,
            opened: true,
            protected: false,
        }
    }

    fn suggested(facts: &[Facts]) -> Vec<&str> {
        let found = suggest(facts);
        facts
            .iter()
            .map(|item| item.id.0.as_str())
            .filter(|id| found.contains_key(&ArtifactId::from(*id)))
            .collect()
    }

    #[test]
    fn each_rule_starts_at_its_limit_and_spares_protected_work() {
        let unopened = |id: &str, idle| Facts {
            opened: false,
            ..item(id, id, idle)
        };
        let facts = [
            unopened("unopened-59", 59),
            unopened("unopened-60", 60),
            item("unused-179", "Tide tables", 179),
            item("unused-180", "Tide tables", 180),
            Facts {
                category: " Archive ".to_owned(),
                ..item("marked", "Old plan", 0)
            },
            Facts {
                protected: true,
                ..unopened("protected", 400)
            },
        ];
        assert_eq!(suggested(&facts), ["unopened-60", "unused-180", "marked"]);
        assert_eq!(
            suggest(&facts)[&ArtifactId::from("unopened-60")],
            "Nobody has opened it. Last changed 60 days ago."
        );
    }

    #[test]
    fn a_missing_visit_means_nothing_before_visits_were_recorded() {
        let mut facts = [item("never", "never", 300), item("unused", "unused", 300)];
        facts[0].opened = false;
        for (recorded, expected) in [
            (59, &[][..]),
            (60, &["never"]),
            (179, &["never"]),
            (180, &["never", "unused"]),
        ] {
            for item in &mut facts {
                item.recorded = recorded;
            }
            assert_eq!(suggested(&facts), expected, "{recorded} days recorded");
        }
    }

    #[test]
    fn a_batch_is_finished_only_when_every_member_is_quiet() {
        let batch = |idle: [i64; 3]| {
            [
                item("one", "Campaign D01 · Plumbers", idle[0]),
                item("two", "Campaign D02 · Dentists", idle[1]),
                item("three", "Campaign D14: Roofers", idle[2]),
            ]
        };
        assert_eq!(suggested(&batch([20, 14, 90])), ["one", "two", "three"]);
        let recent = batch([20, 14, 90]).map(|item| Facts {
            recorded: 13,
            ..item
        });
        assert!(suggested(&recent).is_empty(), "visits recorded for 13 days");
        assert!(suggested(&batch([20, 13, 90])).is_empty());
        assert!(suggested(&batch([20, 14, 90])[..2]).is_empty());

        // A member somebody wants stays, and still counts as part of the batch.
        let mut favorite = batch([20, 14, 90]);
        favorite[1].protected = true;
        assert_eq!(suggested(&favorite), ["one", "three"]);
        favorite[1].idle = 1;
        assert!(suggested(&favorite).is_empty());

        // Another publisher's artifact with the same name is a coincidence.
        let mut mixed = batch([20, 20, 20]);
        mixed[2].client_id = "someone-else".to_owned();
        assert!(suggested(&mixed).is_empty());
    }

    #[test]
    fn batch_names_ignore_numbers_and_need_two_words() {
        for (title, expected) in [
            ("Campaign D01 · Plumbers", Some("campaign d")),
            ("D.E.M.O. Ep 4 — The Toast", Some("d e m")),
            ("Discord Gateway · Design 5", Some("discord gateway")),
            ("Release plan v4.2 - draft", Some("release plan")),
            ("(Draft) Holiday Shorts 2", Some("draft holiday shorts")),
            ("AgentShelf · Observatory", None),
            ("Q3", None),
            ("", None),
        ] {
            assert_eq!(batch_name(title).as_deref(), expected, "{title}");
        }
    }
}
