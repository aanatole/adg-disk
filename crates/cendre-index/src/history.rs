//! Base historique embarquée `redb` : scans, agrégats par répertoire, propriétaires et créateurs observés.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use cendre_core::{NodeId, ScanDiff, ScanTree, diff_maps};
use cendre_sources::AttributionReport;
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};

const SCANS_TABLE: TableDefinition<u64, &[u8]> = TableDefinition::new("scans");
const DIR_HISTORY_TABLE: TableDefinition<(u64, &str), (u64, u64)> =
    TableDefinition::new("dir_history");
const OWNER_HISTORY_TABLE: TableDefinition<(u64, &str), (u64, u64)> =
    TableDefinition::new("owner_history");
const OBSERVED_CREATORS_TABLE: TableDefinition<&str, &str> =
    TableDefinition::new("observed_creators");

/// Métadonnées d'un scan historisé.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanRecord {
    pub scan_id: u64,
    pub timestamp: i64,
    pub root_path: String,
    pub total_allocated: u64,
    pub total_apparent: u64,
    pub duration_ms: u64,
}

/// Évolution d'un programme/propriétaire entre deux scans.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OwnerDiff {
    pub owner: String,
    pub old_allocated: u64,
    pub new_allocated: u64,
    pub delta_allocated: i64,
}

/// Synthèse de croissance entre deux scans.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrowthSummary {
    pub dir_diff: ScanDiff,
    pub owner_diffs: Vec<OwnerDiff>,
}

/// Point horodaté `(timestamp_unix, allocated_bytes)`.
pub type TimeSeriesPoint = (i64, u64);

/// Série temporelle nommée pour un propriétaire.
pub type OwnerSeries = (String, Vec<TimeSeriesPoint>);

/// Store transactionnel `redb`.
pub struct HistoryStore {
    db: Database,
}

impl HistoryStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("création répertoire {}", parent.display()))?;
        }
        let db = Database::create(path)
            .with_context(|| format!("ouverture base redb {}", path.display()))?;

        // Initialiser les tables au premier démarrage.
        let write_txn = db.begin_write()?;
        {
            let _ = write_txn.open_table(SCANS_TABLE)?;
            let _ = write_txn.open_table(DIR_HISTORY_TABLE)?;
            let _ = write_txn.open_table(OWNER_HISTORY_TABLE)?;
            let _ = write_txn.open_table(OBSERVED_CREATORS_TABLE)?;
        }
        write_txn.commit()?;

        Ok(Self { db })
    }

    /// Enregistre un scan et son attribution dans `redb`. Retourne `scan_id`.
    pub fn record_scan(
        &self,
        tree: &ScanTree,
        report: &AttributionReport,
        max_depth: usize,
    ) -> Result<u64> {
        let dir_summary = tree.summary_at_depth(max_depth);
        let root_node = tree.get(NodeId::ROOT).copied();
        let total_alloc = root_node.map(|n| n.allocated_bytes).unwrap_or(0);
        let total_app = root_node.map(|n| n.apparent_bytes).unwrap_or(0);

        let write_txn = self.db.begin_write()?;
        let scan_id = {
            let mut scans = write_txn.open_table(SCANS_TABLE)?;
            let next_id = scans.last()?.map(|(k, _)| k.value() + 1).unwrap_or(1);

            let record = ScanRecord {
                scan_id: next_id,
                timestamp: tree.scanned_at,
                root_path: tree.root_path.to_string_lossy().into_owned(),
                total_allocated: total_alloc,
                total_apparent: total_app,
                duration_ms: tree.scan_duration_ms,
            };
            let encoded = postcard::to_stdvec(&record)?;
            scans.insert(next_id, encoded.as_slice())?;

            let mut dirs = write_txn.open_table(DIR_HISTORY_TABLE)?;
            for (path, (alloc, app)) in &dir_summary {
                dirs.insert((next_id, path.as_str()), (*alloc, *app))?;
            }

            let mut owners = write_txn.open_table(OWNER_HISTORY_TABLE)?;
            for prog in &report.programs {
                owners.insert(
                    (next_id, prog.name.as_str()),
                    (prog.allocated_bytes, prog.apparent_bytes),
                )?;
            }
            if report.orphan_bytes > 0 {
                owners.insert(
                    (next_id, "Orphelin"),
                    (report.orphan_bytes, report.orphan_apparent_bytes),
                )?;
            }

            next_id
        };
        write_txn.commit()?;
        Ok(scan_id)
    }

    /// Liste les scans enregistrés (les plus récents en dernier).
    pub fn list_scans(&self, root_filter: Option<&Path>) -> Result<Vec<ScanRecord>> {
        let read_txn = self.db.begin_read()?;
        let table = read_txn.open_table(SCANS_TABLE)?;
        let filter_str = root_filter.map(|p| p.to_string_lossy().into_owned());
        let mut out = Vec::new();
        for entry in table.iter()? {
            let (_, val) = entry?;
            let rec: ScanRecord = postcard::from_bytes(val.value())?;
            if let Some(ref f) = filter_str
                && &rec.root_path != f
            {
                continue;
            }
            out.push(rec);
        }
        Ok(out)
    }

    /// Calcule la croissance entre `old_scan_id` et `new_scan_id`.
    pub fn growth_between(&self, old_scan_id: u64, new_scan_id: u64) -> Result<GrowthSummary> {
        let read_txn = self.db.begin_read()?;
        let scans = read_txn.open_table(SCANS_TABLE)?;
        let old_rec: ScanRecord = scans
            .get(old_scan_id)?
            .map(|v| postcard::from_bytes(v.value()))
            .transpose()?
            .context("ancien scan introuvable")?;
        let new_rec: ScanRecord = scans
            .get(new_scan_id)?
            .map(|v| postcard::from_bytes(v.value()))
            .transpose()?
            .context("nouveau scan introuvable")?;

        let dir_table = read_txn.open_table(DIR_HISTORY_TABLE)?;
        let old_dirs = load_scan_map(&dir_table, old_scan_id)?;
        let new_dirs = load_scan_map(&dir_table, new_scan_id)?;
        let dir_diff = diff_maps(
            &old_dirs,
            &new_dirs,
            old_rec.total_allocated,
            new_rec.total_allocated,
        );

        let owner_table = read_txn.open_table(OWNER_HISTORY_TABLE)?;
        let old_owners = load_scan_map(&owner_table, old_scan_id)?;
        let new_owners = load_scan_map(&owner_table, new_scan_id)?;

        let mut owner_names: Vec<String> = old_owners
            .keys()
            .chain(new_owners.keys())
            .cloned()
            .collect();
        owner_names.sort();
        owner_names.dedup();

        let mut owner_diffs = Vec::new();
        for name in owner_names {
            let old_alloc = old_owners.get(&name).map(|v| v.0).unwrap_or(0);
            let new_alloc = new_owners.get(&name).map(|v| v.0).unwrap_or(0);
            let delta = new_alloc as i64 - old_alloc as i64;
            if delta != 0 {
                owner_diffs.push(OwnerDiff {
                    owner: name,
                    old_allocated: old_alloc,
                    new_allocated: new_alloc,
                    delta_allocated: delta,
                });
            }
        }
        owner_diffs.sort_unstable_by_key(|d| std::cmp::Reverse(d.delta_allocated.abs()));

        Ok(GrowthSummary {
            dir_diff,
            owner_diffs,
        })
    }

    /// Compare le dernier scan avec l'avant-dernier pour `root`.
    pub fn growth_since_previous(
        &self,
        root: &Path,
    ) -> Result<Option<(ScanRecord, ScanRecord, GrowthSummary)>> {
        let scans = self.list_scans(Some(root))?;
        if scans.len() < 2 {
            return Ok(None);
        }
        let old = scans[scans.len() - 2].clone();
        let new = scans[scans.len() - 1].clone();
        let summary = self.growth_between(old.scan_id, new.scan_id)?;
        Ok(Some((old, new, summary)))
    }

    /// Série temporelle `(timestamp, allocated_bytes)` d'un propriétaire.
    pub fn owner_timeseries(&self, owner: &str, root: Option<&Path>) -> Result<Vec<(i64, u64)>> {
        let scans = self.list_scans(root)?;
        let read_txn = self.db.begin_read()?;
        let owner_table = read_txn.open_table(OWNER_HISTORY_TABLE)?;
        let mut points = Vec::with_capacity(scans.len());
        for s in scans {
            let bytes = owner_table
                .get((s.scan_id, owner))?
                .map(|v| v.value().0)
                .unwrap_or(0);
            points.push((s.timestamp, bytes));
        }
        Ok(points)
    }

    /// Séries temporelles des `limit` plus gros propriétaires actuels.
    pub fn top_owners_timeseries(
        &self,
        root: Option<&Path>,
        limit: usize,
    ) -> Result<Vec<OwnerSeries>> {
        let scans = self.list_scans(root)?;
        let Some(latest) = scans.last() else {
            return Ok(Vec::new());
        };
        let read_txn = self.db.begin_read()?;
        let owner_table = read_txn.open_table(OWNER_HISTORY_TABLE)?;
        let latest_map = load_scan_map(&owner_table, latest.scan_id)?;

        let mut ranked: Vec<(String, u64)> = latest_map
            .into_iter()
            .map(|(k, (alloc, _))| (k, alloc))
            .collect();
        ranked.sort_unstable_by_key(|x| std::cmp::Reverse(x.1));
        ranked.truncate(limit);

        let mut series = Vec::with_capacity(ranked.len());
        for (owner, _) in ranked {
            let mut pts = Vec::with_capacity(scans.len());
            for s in &scans {
                let bytes = owner_table
                    .get((s.scan_id, owner.as_str()))?
                    .map(|v| v.value().0)
                    .unwrap_or(0);
                pts.push((s.timestamp, bytes));
            }
            series.push((owner, pts));
        }
        Ok(series)
    }

    /// Enregistre le créateur observé (fanotify) d'un chemin.
    pub fn record_observed_creator(&self, path: &str, creator: &str) -> Result<()> {
        let write_txn = self.db.begin_write()?;
        {
            let mut table = write_txn.open_table(OBSERVED_CREATORS_TABLE)?;
            table.insert(path, creator)?;
        }
        write_txn.commit()?;
        Ok(())
    }

    /// Charge toute la table des créateurs observés (`path -> creator`).
    pub fn load_observed_creators(&self) -> Result<HashMap<String, String>> {
        let read_txn = self.db.begin_read()?;
        let table = read_txn.open_table(OBSERVED_CREATORS_TABLE)?;
        let mut map = HashMap::new();
        for entry in table.iter()? {
            let (k, v) = entry?;
            map.insert(k.value().to_string(), v.value().to_string());
        }
        Ok(map)
    }

    /// Supprime les scans les plus anciens en conservant les `keep_last` derniers.
    pub fn prune_old_scans(&self, keep_last: usize) -> Result<usize> {
        let scans = self.list_scans(None)?;
        if scans.len() <= keep_last {
            return Ok(0);
        }
        let to_remove = &scans[..scans.len() - keep_last];
        let write_txn = self.db.begin_write()?;
        let mut removed = 0usize;
        {
            let mut scan_tbl = write_txn.open_table(SCANS_TABLE)?;
            let mut dir_tbl = write_txn.open_table(DIR_HISTORY_TABLE)?;
            let mut owner_tbl = write_txn.open_table(OWNER_HISTORY_TABLE)?;

            for rec in to_remove {
                scan_tbl.remove(rec.scan_id)?;
                delete_scan_prefix(&mut dir_tbl, rec.scan_id)?;
                delete_scan_prefix(&mut owner_tbl, rec.scan_id)?;
                removed += 1;
            }
        }
        write_txn.commit()?;
        Ok(removed)
    }
}

fn load_scan_map<T>(table: &T, scan_id: u64) -> Result<HashMap<String, (u64, u64)>>
where
    T: ReadableTable<(u64, &'static str), (u64, u64)>,
{
    let mut map = HashMap::new();
    let start = (scan_id, "");
    let end = (scan_id + 1, "");
    for entry in table.range(start..end)? {
        let (k, v) = entry?;
        let (_, path) = k.value();
        map.insert(path.to_string(), v.value());
    }
    Ok(map)
}

fn delete_scan_prefix(
    table: &mut redb::Table<'_, (u64, &str), (u64, u64)>,
    scan_id: u64,
) -> Result<()> {
    let keys: Vec<String> = {
        let mut list = Vec::new();
        let start = (scan_id, "");
        let end = (scan_id + 1, "");
        for entry in table.range(start..end)? {
            let (k, _) = entry?;
            list.push(k.value().1.to_string());
        }
        list
    };
    for key in keys {
        table.remove((scan_id, key.as_str()))?;
    }
    Ok(())
}

/// Regroupe les séries temporelles par propriétaire triées par ordre alphabétique si besoin.
pub fn owner_delta_map(summary: &GrowthSummary) -> BTreeMap<String, i64> {
    summary
        .owner_diffs
        .iter()
        .map(|d| (d.owner.clone(), d.delta_allocated))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cendre_core::FileKind;
    use cendre_sources::{OwnerLayer, ProgramUsage};
    use std::path::PathBuf;

    #[test]
    fn records_scans_and_computes_growth() {
        let tmp = tempfile::tempdir().unwrap();
        let store = HistoryStore::open(&tmp.path().join("history.redb")).unwrap();

        let mut t1 = ScanTree::new(PathBuf::from("/data"));
        t1.scanned_at = 1000;
        let r1 = t1.add_root(0, 0, 1000);
        let d1 = t1.add_child(r1, b"target", FileKind::Directory, 0, 0, 1000);
        t1.add_child(d1, b"a.rlib", FileKind::File, 4096, 4096, 1000);
        t1.aggregate_bottom_up();

        let rep1 = AttributionReport {
            programs: vec![ProgramUsage {
                owner_id: 0,
                name: "cargo".to_string(),
                layer: OwnerLayer::KnownSource,
                confidence: cendre_core::Confidence::Certain,
                allocated_bytes: 4096,
                apparent_bytes: 4096,
                entry_count: 1,
                top_paths: vec![],
            }],
            orphan_bytes: 0,
            orphan_apparent_bytes: 0,
            total_allocated_bytes: 4096,
            owner_names: vec!["cargo".to_string()],
            owner_layers: vec![OwnerLayer::KnownSource],
        };
        store.record_scan(&t1, &rep1, 3).unwrap();

        let mut t2 = ScanTree::new(PathBuf::from("/data"));
        t2.scanned_at = 2000;
        let r2 = t2.add_root(0, 0, 2000);
        let d2 = t2.add_child(r2, b"target", FileKind::Directory, 0, 0, 2000);
        t2.add_child(d2, b"a.rlib", FileKind::File, 4096, 4096, 2000);
        t2.add_child(d2, b"b.rlib", FileKind::File, 16384, 16384, 2000);
        t2.aggregate_bottom_up();

        let rep2 = AttributionReport {
            programs: vec![ProgramUsage {
                owner_id: 0,
                name: "cargo".to_string(),
                layer: OwnerLayer::KnownSource,
                confidence: cendre_core::Confidence::Certain,
                allocated_bytes: 20480,
                apparent_bytes: 20480,
                entry_count: 2,
                top_paths: vec![],
            }],
            orphan_bytes: 0,
            orphan_apparent_bytes: 0,
            total_allocated_bytes: 20480,
            owner_names: vec!["cargo".to_string()],
            owner_layers: vec![OwnerLayer::KnownSource],
        };
        store.record_scan(&t2, &rep2, 3).unwrap();

        let (_, _, growth) = store
            .growth_since_previous(Path::new("/data"))
            .unwrap()
            .unwrap();
        assert_eq!(growth.dir_diff.total_delta_allocated, 16384);
        assert_eq!(growth.owner_diffs[0].owner, "cargo");
        assert_eq!(growth.owner_diffs[0].delta_allocated, 16384);

        let ts = store
            .owner_timeseries("cargo", Some(Path::new("/data")))
            .unwrap();
        assert_eq!(ts, vec![(1000, 4096), (2000, 20480)]);

        store
            .record_observed_creator("/data/foo.iso", "curl")
            .unwrap();
        let creators = store.load_observed_creators().unwrap();
        assert_eq!(
            creators.get("/data/foo.iso").map(String::as_str),
            Some("curl")
        );

        assert_eq!(store.prune_old_scans(1).unwrap(), 1);
        assert_eq!(store.list_scans(None).unwrap().len(), 1);
    }
}
