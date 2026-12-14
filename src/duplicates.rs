//! Compare native v1 rows with immutable imported snapshots and live ledger rows.
use super::{Candidate, Outcome};
use crate::storage::Entry;
use std::collections::HashMap;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Peer<'a> {
    Line(usize),
    Stored(&'a str),
}
#[derive(Debug, PartialEq, Eq)]
pub enum Decision<'a> {
    NotReady,
    New,
    Existing(Peer<'a>),
    Conflict(Peer<'a>),
    Possible(Peer<'a>),
}
// Only native v1 identities belong here. Keep original content even after soft deletion.
pub struct Original<'a> {
    pub id: &'a str,
    pub account: &'a str,
    pub external_id: &'a str,
    pub entry: &'a Entry,
}
fn strong<'a>(account: &'a str, id: &'a str) -> Option<(&'a str, &'a str)> {
    (!account.is_empty() && !id.is_empty()).then_some((account, id))
}
fn weak(e: &Entry) -> (&str, bool, i64) {
    (&e.day, e.income, e.fen)
}
/// One representative per weak match avoids quadratic expansion on large files.
pub fn compare<'a>(
    rows: &[Candidate],
    originals: &[Original<'a>],
    live: impl IntoIterator<Item = (&'a str, &'a Entry)>,
) -> Vec<Decision<'a>> {
    let mut known = HashMap::new();
    let mut similar = HashMap::new();
    for o in originals {
        if let Some(key) = strong(o.account, o.external_id) {
            known.insert(key, (Peer::Stored(o.id), o.entry));
        }
    }
    for (id, e) in live {
        similar.entry(weak(e)).or_insert(Peer::Stored(id));
    }
    let mut result = Vec::with_capacity(rows.len());
    let mut first: HashMap<_, (usize, Peer<'a>, &Entry)> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        let Outcome::Ready(e) = &row.state else {
            result.push(Decision::NotReady);
            continue;
        };
        let here = Peer::Line(row.line);
        if let Some(key) = strong(&row.account, &row.external_id) {
            if let Some(&(peer, original)) = known.get(&key) {
                result.push(if original == e {
                    Decision::Existing(peer)
                } else {
                    Decision::Conflict(peer)
                });
                continue;
            }
            if let Some(&(j, peer, original)) = first.get(&key) {
                if original != e || rows[j].event != row.event {
                    result[j] = Decision::Conflict(here);
                }
                result.push(if matches!(result[j], Decision::Conflict(_)) {
                    Decision::Conflict(peer)
                } else {
                    Decision::Existing(peer)
                });
                continue;
            }
            first.insert(key, (i, here, e));
        }
        if row.event.is_some() {
            result.push(Decision::New);
            continue;
        }
        result.push(match similar.get(&weak(e)) {
            Some(&peer) => Decision::Possible(peer),
            None => Decision::New,
        });
        similar.entry(weak(e)).or_insert(here);
    }
    // If a later row disputed the first one, earlier copies are disputed too.
    for (i, row) in rows.iter().enumerate() {
        if let Decision::Existing(Peer::Line(line)) = result[i]
            && let Some(&(j, _, _)) = first.get(&(row.account.as_str(), row.external_id.as_str()))
            && matches!(result[j], Decision::Conflict(_))
        {
            result[i] = Decision::Conflict(Peer::Line(line));
        }
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    use Decision::*;
    use Peer::*;
    fn row(line: usize, account: &str, note: &str) -> Candidate {
        Candidate {
            manual_only: false,
            event: None,
            line,
            account: account.into(),
            external_id: "01".into(),
            state: Outcome::Ready(Entry {
                merchant: None,
                occurred_time: None,
                day: "2026-01-01".into(),
                income: false,
                fen: 123,
                category: "交通".into(),
                note: note.into(),
            }),
        }
    }
    #[test]
    fn dispute_blocks_whole_group() {
        let mut rows = vec![row(3, "a", "x"), row(4, "a", "x")];
        assert_eq!(compare(&rows, &[], []), [New, Existing(Line(3))]);
        rows.push(row(5, "a", "y"));
        assert_eq!(
            compare(&rows, &[], []),
            [Conflict(Line(5)), Conflict(Line(3)), Conflict(Line(3))]
        );
    }
    #[test]
    fn deleted_snapshot_and_live_manual() {
        let base = row(1, "a", "x");
        let Outcome::Ready(ref e) = base.state else {
            panic!()
        };
        let saved = [Original {
            id: "deleted",
            account: "a",
            external_id: "01",
            entry: e,
        }];
        let rows = [
            row(3, "a", "x"),
            row(4, "a", "y"),
            row(5, "b", "x"),
            row(6, "", "x"),
        ];
        assert_eq!(
            compare(&rows, &saved, []),
            [
                Existing(Stored("deleted")),
                Conflict(Stored("deleted")),
                New,
                Possible(Line(5))
            ]
        );
        assert_eq!(
            compare(&rows[3..], &[], [("manual", e)]),
            [Possible(Stored("manual"))]
        );
    }
}
