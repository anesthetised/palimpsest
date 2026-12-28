//! Offline, whole-store logical transfer. Read the old schema through a
//! read-only attachment so exporting cannot trigger an upstream migration.
mod publish;

use super::{
    Metadata, Result, Store, edge, fact_key, index, reuse, validate_request_id, visibility,
};
use crate::embedding::{Embedder, Embedding, Role, Space};
use crate::{Assessment, Basis, Error};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use yantrikdb::{LinkType, YantrikDB, YantrikDbError as DbError, provenance::WriteAdmission};

const LIMIT: u64 = 64 * 1024 * 1024;
const HEADER: &[u8] = b"palimpsest-snapshot-v1\n";
const INVALID: Error = Error::Invalid("invalid or unsupported snapshot");
const TOO_LARGE: Error = Error::Invalid("snapshot exceeds 64 MiB");

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    records: Vec<Item>,
    links: Vec<Link>,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    id: String,
    namespace: String,
    text: String,
    // Preserve the exact SQLite REAL without relying on JSON number rounding.
    recorded_at: String,
    metadata: Metadata,
    receipt: Option<Receipt>,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    id: String,
    digest: String,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    source: String,
    target: String,
    kind: String,
}

impl Archive {
    fn read(source: &reuse::Source) -> Result<Self> {
        let db = &source.prior.db;
        let hidden = visibility::hidden(db, "prior")?;
        Self::load(db, "prior", &hidden, None)
    }

    fn load(
        db: &YantrikDB,
        schema: &str,
        hidden: &HashSet<String>,
        only: Option<&str>,
    ) -> Result<Self> {
        let conn = db.conn();
        let record_filter = if only.is_some() { "WHERE rid = ?1" } else { "" };
        let link_filter = if only.is_some() {
            "WHERE source_rid = ?1"
        } else {
            ""
        };
        // Refuse to silently omit unsupported lifecycle states or foreign rows.
        let mut stmt = conn
            .prepare(&format!(
                "SELECT rid, namespace, text, created_at, metadata, source = 'palimpsest'
                AND consolidation_status = 'active' AND storage_tier = 'hot' AND erased_at IS NULL
                AND fact_key IS json_extract(metadata, '$.fact_key')
             FROM {schema}.memories {record_filter} ORDER BY rowid"
            ))
            .map_err(DbError::from)?;
        let mut rows = match only {
            Some(id) => stmt.query([id]),
            None => stmt.query([]),
        }
        .map_err(DbError::from)?;
        let mut records = Vec::new();
        let mut size = 0;
        while let Some(row) = rows.next().map_err(DbError::from)? {
            let id: String = row.get(0).map_err(DbError::from)?;
            if hidden.contains(&id) {
                continue;
            }
            if !row.get::<_, bool>(5).map_err(DbError::from)? {
                return Err(INVALID);
            }
            let raw = row.get::<_, String>(4).map_err(DbError::from)?;
            let mut fields: serde_json::Value = serde_json::from_str(&raw).map_err(|_| INVALID)?;
            let receipt = fields
                .as_object_mut()
                .ok_or(INVALID)?
                .remove("palimpsest_request")
                .map(serde_json::from_value)
                .transpose()
                .map_err(|_| INVALID)?;
            let metadata: Metadata = serde_json::from_value(fields.clone()).map_err(|_| INVALID)?;
            if serde_json::to_value(&metadata).map_err(Error::Metadata)? != fields {
                return Err(INVALID);
            }
            let item = Item {
                id,
                namespace: row.get(1).map_err(DbError::from)?,
                text: row.get(2).map_err(DbError::from)?,
                recorded_at: row.get::<_, f64>(3).map_err(DbError::from)?.to_string(),
                metadata,
                receipt,
            };
            if schema == "prior" {
                size += serde_json::to_vec(&item).map_err(Error::Metadata)?.len() as u64;
                if size > LIMIT {
                    return Err(TOO_LARGE);
                }
            }
            records.push(item);
        }
        let mut links = Vec::new();
        let mut trimmed = HashSet::new();
        let mut stmt = conn.prepare(
            &format!("SELECT source_rid, target_rid, link_type, status = 'active' AND selection_state = 'selected'
             FROM {schema}.record_links {link_filter} ORDER BY created_at, rowid")
        ).map_err(DbError::from)?;
        let mut rows = match only {
            Some(id) => stmt.query([id]),
            None => stmt.query([]),
        }
        .map_err(DbError::from)?;
        while let Some(row) = rows.next().map_err(DbError::from)? {
            if !row.get::<_, bool>(3).map_err(DbError::from)? {
                return Err(INVALID);
            }
            let link = Link {
                source: row.get(0).map_err(DbError::from)?,
                target: row.get(1).map_err(DbError::from)?,
                kind: row.get(2).map_err(DbError::from)?,
            };
            if hidden.contains(&link.source) {
                continue;
            }
            if hidden.contains(&link.target) {
                if !matches!(link.kind.as_str(), "supersedes" | "custom:related_to") {
                    return Err(Error::IncompatibleStore);
                }
                trimmed.insert(link.source);
                continue;
            }
            if schema == "prior" {
                size += serde_json::to_vec(&link).map_err(Error::Metadata)?.len() as u64;
                if size > LIMIT {
                    return Err(TOO_LARGE);
                }
            }
            links.push(link);
        }
        // A digest for the original payload would still attest to a hidden target.
        for item in &mut records {
            if trimmed.contains(&item.id) {
                item.receipt = None;
            }
        }
        Ok(Self { records, links })
    }

    fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let body = serde_json::to_vec(self).map_err(Error::Metadata)?;
        if body.len() + HEADER.len() + 65 > LIMIT as usize {
            return Err(TOO_LARGE);
        }
        Ok([
            HEADER,
            blake3::hash(&body).to_hex().as_bytes(),
            b"\n",
            &body,
        ]
        .concat())
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        let frame = bytes.strip_prefix(HEADER).ok_or(INVALID)?;
        let (digest, body) = frame.split_at_checked(65).ok_or(INVALID)?;
        if digest[64] != b'\n' || digest[..64] != *blake3::hash(body).to_hex().as_bytes() {
            return Err(INVALID);
        }
        let data: Self = serde_json::from_slice(body).map_err(|_| INVALID)?;
        data.validate()?;
        Ok(data)
    }

    fn validate(&self) -> Result<()> {
        let mut edges = BTreeMap::<_, Vec<_>>::new();
        let mut unique = HashSet::new();
        for link in &self.links {
            if !unique.insert((&link.source, &link.kind, &link.target)) {
                return Err(INVALID);
            }
            edges.entry(&link.source).or_default().push(link);
        }
        let mut receipts = HashSet::new();
        let mut prior = BTreeMap::<_, (&Item, Vec<&str>)>::new();
        let mut superseded = HashSet::new();
        for item in &self.records {
            let Item {
                id,
                namespace,
                text,
                receipt,
                metadata,
                ..
            } = item;
            if id.is_empty()
                || id.len() > 128
                || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                || text.trim().is_empty()
                || namespace.is_empty()
                || namespace.trim() != namespace
            {
                return Err(INVALID);
            }
            item.time()?;
            if let Some(r) = receipt {
                validate_request_id(&r.id)?;
                if !receipts.insert((namespace, &r.id))
                    || r.digest.len() != 64
                    || !r
                        .digest
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                {
                    return Err(INVALID);
                }
            }
            let mut origins = Vec::new();
            let mut corrections = None;
            let mut disputes = None;
            let mut related = false;
            for l in edges.remove(id).unwrap_or_default() {
                // Insertion order is topological. This also rejects cycles.
                let (target, sources) = prior.get(&l.target).ok_or(INVALID)?;
                if target.namespace != *namespace {
                    return Err(INVALID);
                }
                use Metadata::{Claim, Observation};
                match (metadata, l.kind.as_str(), &target.metadata) {
                    (Observation { .. }, "custom:corrects", Observation { .. })
                        if corrections.is_none() =>
                    {
                        corrections = Some(&l.target)
                    }
                    (Observation { .. }, "custom:related_to", Observation { .. }) if !related => {
                        related = true
                    }
                    (Observation { .. }, "contradicts", _) if disputes.is_none() => {
                        disputes = Some(&l.target)
                    }
                    (Claim { .. }, "derived_from", _) => {
                        // Only two distinct origins are needed to check corroboration.
                        for source in sources {
                            if origins.len() < 2 && !origins.contains(source) {
                                origins.push(*source);
                            }
                        }
                    }
                    (Claim { fact_key: a, .. }, "supersedes", Claim { fact_key: b, .. })
                        if a == b && superseded.insert(&l.target) => {}
                    _ => return Err(INVALID),
                }
            }
            match metadata {
                Metadata::Observation {
                    origin,
                    reported_by,
                    ..
                } => {
                    if origin.trim().is_empty()
                        || reported_by.trim().is_empty()
                        || (corrections.is_some() && corrections == disputes)
                    {
                        return Err(INVALID);
                    }
                    origins.push(origin.as_str());
                }
                Metadata::Claim {
                    fact_key: key,
                    author,
                    assessment,
                } => {
                    if origins.is_empty() || author.trim().is_empty() || fact_key(key)? != *key {
                        return Err(INVALID);
                    }
                    if let Assessment::Assessed {
                        basis, rationale, ..
                    } = assessment
                        && (basis.is_empty()
                            || rationale.trim().is_empty()
                            || (basis.contains(&Basis::IndependentCorroboration)
                                && origins.len() < 2))
                    {
                        return Err(INVALID);
                    }
                }
            }
            if prior.insert(id, (item, origins)).is_some() {
                return Err(INVALID);
            }
        }
        if !edges.is_empty() {
            return Err(INVALID);
        }
        Ok(())
    }

    fn build(&self, dir: &Path, model: impl Embedder + 'static) -> Result<()> {
        // Restore can exceed the pending operation queue just like ordinary writes.
        // The staging directory was created exclusively by publish::directory.
        let mut store = Store::open(dir, model)?;
        self.populate(&store.db, store.vector_space(), |item| {
            Embedding::encode(store.model.as_mut(), Role::Passage, &item.text)
        })
    }

    fn populate(
        &self,
        db: &YantrikDB,
        space: Space,
        mut passage: impl FnMut(&Item) -> Result<Embedding>,
    ) -> Result<()> {
        let tag = serde_json::to_string(&space).map_err(Error::Metadata)?;
        for item in &self.records {
            let timestamp = item.time()?;
            let mut metadata = serde_json::to_value(&item.metadata).map_err(Error::Metadata)?;
            if let Some(r) = &item.receipt {
                metadata["palimpsest_request"] =
                    serde_json::to_value(r).map_err(Error::Metadata)?;
            }
            let kind = match item.metadata {
                Metadata::Observation { .. } => "episodic",
                Metadata::Claim { .. } => "semantic",
            };
            let vector = passage(item)?;
            let micros = (timestamp * 1e6).round() as i64;
            super::with_backpressure(|| {
                db.record_with_rid(
                    &item.id,
                    &item.text,
                    kind,
                    0.5,
                    0.,
                    604800.,
                    &metadata,
                    &vector.values,
                    &item.namespace,
                    0.5,
                    "general",
                    "palimpsest",
                    None,
                    micros,
                    &[],
                    &tag,
                    None,
                    WriteAdmission::Origin,
                )
            })?;
            // The import API takes microseconds. timeline compares the full REAL.
            if micros as f64 / 1e6 != timestamp {
                db.conn()
                    .execute(
                        "UPDATE memories SET created_at=?1 WHERE rid=?2",
                        (timestamp, &item.id),
                    )
                    .map_err(DbError::from)?;
            }
        }
        for link in &self.links {
            super::with_backpressure(|| {
                db.link(
                    &link.source,
                    &edge(&link.target, LinkType::from_str_lenient(&link.kind)),
                )
            })?;
        }
        Ok(())
    }
}

/// Build an isolated search index, or append one just-committed visible record.
/// Keep the original timestamps and vectors, without calling the encoder.
pub(super) fn project(
    source: &YantrikDB,
    db: &YantrikDB,
    space: Space,
    hidden: &HashSet<String>,
    only: Option<&str>,
) -> Result<()> {
    let data = Archive::load(source, "main", hidden, only)?;
    if only.is_some() {
        if data.records.len() != 1 {
            return Err(Error::IncompatibleStore);
        }
    } else {
        data.validate()?;
    }
    let generation = source.search_generation();
    data.populate(db, space, |item| {
        index::read_passage(source, space, generation, &item.namespace, &item.id)?
            .ok_or(Error::IncompatibleStore)
    })
}

impl Item {
    fn time(&self) -> Result<f64> {
        let t: f64 = self.recorded_at.parse().map_err(|_| INVALID)?;
        if !(0.0..i64::MAX as f64 / 1e6).contains(&t) {
            return Err(INVALID);
        }
        Ok(t)
    }
}

impl Store {
    /// Export every namespace of a stopped, checkpointed store to a new file.
    pub fn export_snapshot(dir: &Path, archive: &Path) -> Result<usize> {
        #[cfg(windows)]
        crate::platform::local_path(archive).map_err(Error::Io)?;
        let source = reuse::Source::lock(dir)?;
        let parent = archive
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if parent
            .canonicalize()
            .map_err(Error::Io)?
            .starts_with(dir.canonicalize().map_err(Error::Io)?)
        {
            return Err(Error::Invalid("choose an archive outside the source store"));
        }
        let data = Archive::read(&source)?;
        publish::file(archive, &data.encode()?)?;
        Ok(data.records.len())
    }

    /// Restore a complete snapshot to a new directory, encoding passages locally.
    pub fn restore_snapshot(
        archive: &Path,
        dir: &Path,
        model: impl Embedder + 'static,
    ) -> Result<usize> {
        #[cfg(windows)]
        for path in [archive, dir] {
            crate::platform::local_path(path).map_err(Error::Io)?;
        }
        if !archive.symlink_metadata().map_err(Error::Io)?.is_file() {
            return Err(INVALID);
        }
        let mut bytes = Vec::new();
        File::open(archive)
            .map_err(Error::Io)?
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(Error::Io)?;
        if bytes.len() as u64 > LIMIT {
            return Err(TOO_LARGE);
        }
        let data = Archive::decode(&bytes)?;
        drop(bytes);
        publish::directory(dir, |stage| {
            data.build(stage, model)?;
            // Inspect the checkpoint, including original link order and receipts.
            // Never publish an import that only succeeded in memory.
            let restored = reuse::Source::lock(stage)?;
            if Archive::read(&restored)? != data {
                return Err(Error::Invalid(
                    "restored snapshot did not match the archive",
                ));
            }
            Ok(())
        })?;
        Ok(data.records.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Observation, Write, embedding::Hashed};
    use std::fs;

    #[test]
    fn rejects_damaged_or_inconsistent_graphs_before_publication() {
        let root = tempfile::tempdir().unwrap();
        let db = root.path().join("store");
        let archive = root.path().join("snapshot");
        let dest = root.path().join("restored");
        crate::platform::private_dir(&db).unwrap();
        {
            let mut store = Store::open(&db, Hashed).unwrap();
            let mut ns = store.namespace("demo").unwrap();
            let observation = |correction| Write::Observe {
                report: Observation {
                    text: "record".into(),
                    origin: "one".into(),
                    reported_by: "lab".into(),
                    occurred_at: None,
                },
                correction,
                contradicts: None,
                related_to: None,
            };
            let first = ns.write_once("one", observation(None)).unwrap();
            ns.write_once("two", observation(Some(first))).unwrap();
        }
        let sidecar = db.join("memory.db-wal");
        assert!(Store::export_snapshot(&db, &sidecar).is_err());
        assert!(!sidecar.exists());
        Store::export_snapshot(&db, &archive).unwrap();
        let mut bytes = fs::read(&archive).unwrap();
        let graph = Archive::decode(&bytes).unwrap();
        bytes[0] ^= 1;
        assert!(Archive::decode(&bytes).is_err());
        bytes[0] ^= 1;
        *bytes.last_mut().unwrap() ^= 1;
        assert!(Archive::decode(&bytes).is_err());
        let original = serde_json::to_value(graph).unwrap();
        let mut graphs = Vec::new();
        for (field, value) in [
            ("/records/1/id", original["records"][0]["id"].clone()),
            ("/records/1/receipt/id", "one".into()),
            ("/records/1/receipt/digest", "bad".into()),
            ("/records/1/namespace", "other".into()),
            ("/links/0/kind", "derived_from".into()),
            ("/links/0/target", "unknown".into()),
            ("/links/0/source", original["links"][0]["target"].clone()),
        ] {
            let mut edited = original.clone();
            *edited.pointer_mut(field).unwrap() = value;
            graphs.push(edited);
        }
        for edited in graphs {
            let body = serde_json::to_vec(&edited).unwrap();
            let data = [
                HEADER,
                blake3::hash(&body).to_hex().as_bytes(),
                b"\n",
                &body,
            ]
            .concat();
            fs::write(&archive, data).unwrap();
            assert!(Store::restore_snapshot(&archive, &dest, Hashed).is_err());
            assert!(!dest.exists());
        }
    }

    #[test]
    fn partial_build_and_late_collision_cannot_publish() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("store");
        let attempt = || {
            publish::directory(&dest, |stage| {
                fs::write(stage.join("partial"), b"partial").unwrap();
                Err(INVALID)
            })
        };
        assert!(attempt().is_err());
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
        let result = publish::directory(&dest, |_| {
            fs::create_dir(&dest).unwrap();
            Ok(())
        });
        assert!(result.is_err());
        assert!(dest.is_dir());
        assert_eq!(root.path().read_dir().unwrap().count(), 1);
    }
}
