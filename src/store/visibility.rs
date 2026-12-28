//! Offline visibility changes under the owner lock. The durable graph is
//! never edited. Reads use an index containing only the visible subgraph.
use super::{Result, Store, index, reuse, snapshot};
use crate::{Error, embedding::Space};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use yantrikdb::engine::materializer::{AllWorkerGuards, spawn_all_workers};
use yantrikdb::{YantrikDB, YantrikDbError as DbError};

const KEY: &str = "palimpsest.visibility.v1";
const STALE: Error = Error::Invalid("visibility changed or invalid confirmation. Preview again");

#[derive(Debug, Serialize)]
pub struct VisibilityChange {
    pub affected: usize,
    pub token: String,
    pub applied: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    // Explicit roots only. A shared descendant may have several reasons to stay hidden.
    roots: Roots,
    last: Receipt,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    id: String,
    namespace: String,
    hide: bool,
    token: String,
    affected: usize,
}

impl State {
    fn read(db: &YantrikDB, schema: &str) -> Result<Option<Self>> {
        let conn = db.conn();
        let mut stmt = conn
            .prepare(&format!("SELECT value FROM {schema}.meta WHERE key=?1"))
            .map_err(DbError::from)?;
        let mut rows = stmt.query([KEY]).map_err(DbError::from)?;
        let Some(row) = rows.next().map_err(DbError::from)? else {
            return Ok(None);
        };
        let raw: String = row.get(0).map_err(|_| Error::IncompatibleStore)?;
        let (checksum, json) = raw.split_once('\n').ok_or(Error::IncompatibleStore)?;
        if checksum != blake3::hash(json.as_bytes()).to_hex().as_str() {
            return Err(Error::IncompatibleStore);
        }
        let state: Self = serde_json::from_str(json).map_err(|_| Error::IncompatibleStore)?;
        Ok(Some(state))
    }

    fn save(&self, db: &YantrikDB, path: &Path) -> Result<()> {
        let json = serde_json::to_string(self).map_err(Error::Metadata)?;
        let value = format!("{}\n{json}", blake3::hash(json.as_bytes()).to_hex());
        // Reattach the same checkpoint for a single atomic write, still under
        // the owner lock. A preview never opens the file for writing.
        let conn = db.conn();
        conn.execute_batch("DETACH DATABASE prior")
            .map_err(DbError::from)?;
        conn.execute(
            "ATTACH DATABASE ?1 AS target",
            [path.to_str().ok_or(Error::IncompatibleStore)?],
        )
        .map_err(DbError::from)?;
        conn.execute(
            "INSERT OR REPLACE INTO target.meta(key,value) VALUES (?1,?2)",
            (KEY, value),
        )
        .map_err(DbError::from)?;
        Ok(())
    }
}

type Roots = BTreeMap<String, String>;
type Hidden = HashSet<String>;

fn closure(db: &YantrikDB, schema: &str, roots: &Roots) -> Result<Hidden> {
    if roots.is_empty() {
        return Ok(Hidden::new());
    }
    let json = serde_json::to_string(roots).map_err(Error::Metadata)?;
    let conn = db.conn();
    // UNION deduplicates shared dependencies. Walk supersedes toward older
    // versions so a hidden successor can never promote its predecessor.
    let mut stmt = conn
        .prepare(&format!(
            "WITH RECURSIVE hidden(id) AS (
           SELECT m.rid FROM json_each(?1) r JOIN {schema}.memories m
             ON m.rid = r.key AND m.namespace = r.value
           UNION
           SELECT l.source_rid FROM hidden h JOIN {schema}.record_links l ON l.target_rid=h.id
             WHERE l.link_type IN ('derived_from','custom:corrects','contradicts')
           UNION
           SELECT l.target_rid FROM hidden h JOIN {schema}.record_links l ON l.source_rid=h.id
             WHERE l.link_type='supersedes'
         ) SELECT id FROM hidden"
        ))
        .map_err(DbError::from)?;
    let ids = stmt
        .query_map([json], |row| row.get::<_, String>(0))
        .map_err(DbError::from)?
        .collect::<std::result::Result<Hidden, _>>()
        .map_err(DbError::from)?;
    if !roots.keys().all(|id| ids.contains(id)) {
        return Err(Error::IncompatibleStore);
    }
    Ok(ids)
}

pub(super) fn hidden(db: &YantrikDB, schema: &str) -> Result<Hidden> {
    match State::read(db, schema)? {
        None => Ok(Hidden::new()),
        Some(state) => closure(db, schema, &state.roots),
    }
}

impl Store {
    /// Preview or confirm suppression of a record and its dependents on a stopped store.
    pub fn forget(
        dir: &Path,
        namespace: &str,
        id: &str,
        confirm: Option<&str>,
    ) -> Result<VisibilityChange> {
        change(dir, namespace, id, true, confirm)
    }

    /// Remove one explicit suppression. Other roots still apply.
    pub fn recover(
        dir: &Path,
        namespace: &str,
        id: &str,
        confirm: Option<&str>,
    ) -> Result<VisibilityChange> {
        change(dir, namespace, id, false, confirm)
    }
}

fn change(
    dir: &Path,
    namespace: &str,
    id: &str,
    hide: bool,
    confirm: Option<&str>,
) -> Result<VisibilityChange> {
    let source = reuse::Source::lock(dir)?;
    if source.prior.space.is_none() {
        return Err(Error::IncompatibleStore);
    }
    let db = &source.prior.db;
    let state = State::read(db, "prior")?;
    let found: bool = db
        .conn()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM prior.memories WHERE namespace=?1 AND rid=?2)",
            [namespace, id],
            |r| r.get(0),
        )
        .map_err(DbError::from)?;
    if !found {
        return Err(Error::Invalid("unknown record in this namespace"));
    }
    if let Some(State { last, .. }) = &state
        && confirm == Some(last.token.as_str())
        && last.hide == hide
        && last.id == id
        && last.namespace == namespace
    {
        return Ok(VisibilityChange {
            token: last.token.clone(),
            affected: last.affected,
            applied: true,
        });
    }
    let mut roots = state.map(|s| s.roots).unwrap_or_default();
    let before = closure(db, "prior", &roots)?;
    if roots.contains_key(id) == hide {
        return Err(if confirm.is_some() {
            STALE
        } else if hide {
            Error::Invalid("record already explicitly hidden")
        } else {
            Error::Invalid("record has no explicit suppression")
        });
    }
    if hide {
        roots.insert(id.into(), namespace.into());
    } else {
        roots.remove(id);
    }
    let affected = closure(db, "prior", &roots)?
        .symmetric_difference(&before)
        .count();
    let path = dir.canonicalize().map_err(Error::Io)?.join("memory.db");
    // Bind to the exact checkpoint, including the previous receipt (ABA).
    let mut hash = blake3::Hasher::new();
    hash.update(
        &serde_json::to_vec(&(
            KEY,
            path.as_os_str().as_encoded_bytes(),
            namespace,
            id,
            hide,
        ))
        .map_err(Error::Metadata)?,
    );
    hash.update_reader(File::open(&path).map_err(Error::Io)?)
        .map_err(Error::Io)?;
    let token = hash.finalize().to_hex().to_string();
    if let Some(expected) = confirm {
        if expected != token {
            return Err(STALE);
        }
        State {
            roots,
            last: Receipt {
                id: id.into(),
                namespace: namespace.into(),
                hide,
                affected,
                token: token.clone(),
            },
        }
        .save(db, &path)?;
    }
    Ok(VisibilityChange {
        affected,
        token,
        applied: confirm.is_some(),
    })
}

pub(super) struct View {
    _workers: AllWorkerGuards,
    db: Arc<YantrikDB>,
    hidden: Hidden,
    failed: bool,
}

impl View {
    pub(super) fn open(source: &YantrikDB, space: Space) -> Result<Option<Self>> {
        let Some(state) = State::read(source, "main")? else {
            return Ok(None);
        };
        if state.roots.is_empty() {
            return Ok(None);
        }
        let hidden = closure(source, "main", &state.roots)?;
        let db = Arc::new(YantrikDB::new(":memory:", space.dimensions)?);
        let workers = spawn_all_workers(&db, 1);
        let tag = serde_json::to_string(&space).map_err(Error::Metadata)?;
        db.conn()
            .execute(index::SET_SPACE, [&tag])
            .map_err(DbError::from)?;
        snapshot::project(source, &db, space, &hidden, None)?;
        Ok(Some(Self {
            db,
            _workers: workers,
            hidden,
            failed: false,
        }))
    }

    pub(super) fn db(&self) -> Result<&YantrikDB> {
        if self.failed {
            return Err(Error::Invalid(
                "visibility index unavailable. Reopen the store",
            ));
        }
        Ok(&self.db)
    }

    // Ordinary writes can only reference visible records. No existing root's
    // closure can grow until the next offline change.
    pub(super) fn append(&mut self, source: &YantrikDB, space: Space, id: &str) -> Result<()> {
        self.failed = true;
        snapshot::project(source, &self.db, space, &self.hidden, Some(id))?;
        self.failed = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Observation, Write, embedding::Hashed};
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn failed_index_append_blocks_use_until_replay_after_restart() {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let report = |text: &str| Observation {
            text: text.into(),
            origin: "letter".into(),
            reported_by: "dispatch".into(),
            occurred_at: None,
        };
        let mut store = Store::open(dir.path(), Hashed).unwrap();
        let root = store
            .namespace("demo")
            .unwrap()
            .observe(report("first"), None)
            .unwrap();
        drop(store);
        let token = Store::forget(dir.path(), "demo", &root, None)
            .unwrap()
            .token;
        Store::forget(dir.path(), "demo", &root, Some(&token)).unwrap();

        let mut store = Store::open(dir.path(), Hashed).unwrap();
        store
            .view
            .as_ref()
            .unwrap()
            .db
            .conn()
            .execute_batch(
                "CREATE TEMP TRIGGER fail_append BEFORE INSERT ON memories
             BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
            )
            .unwrap();
        let mut ns = store.namespace("demo").unwrap();
        let write = || Write::Observe {
            report: report("second"),
            correction: None,
            contradicts: None,
            related_to: None,
        };
        assert!(ns.write_once("once", write()).is_err());
        assert!(ns.timeline(None, None, None, 2).is_err());
        assert!(ns.write_once("once", write()).is_err());
        assert!(ns.observe(report("third"), None).is_err());
        drop(store);

        let mut store = Store::open(dir.path(), Hashed).unwrap();
        let mut ns = store.namespace("demo").unwrap();
        let page = ns.timeline(None, None, None, 2).unwrap();
        assert_eq!(page.hits.len(), 1);
        let replay = ns.write_once("once", write()).unwrap();
        assert!(
            matches!(&page.hits[0].hit, crate::RecallHit::Observation {id, ..} if *id == replay)
        );
        assert!(ns.get(&root).is_err());
    }
}
