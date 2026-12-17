//! Export et import JSON compatibles `ncdu` v1 (`[1, 0, metadata, root_array]`).

use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::tree::{FileKind, NodeId, ScanTree};

/// Exporte un `ScanTree` au format JSON ncdu v1.
pub fn export_ncdu_json<W: Write>(tree: &ScanTree, mut writer: W) -> Result<()> {
    let meta = json!({
        "progname": "cendre",
        "progver": env!("CARGO_PKG_VERSION"),
        "timestamp": tree.scanned_at,
    });
    let root_val = if tree.nodes.is_empty() {
        Value::Null
    } else {
        node_to_ncdu_value(tree, NodeId::ROOT, Some(tree.root_path.to_string_lossy().as_ref()))
    };
    let payload = json!([1, 0, meta, root_val]);
    serde_json::to_writer(&mut writer, &payload).context("écriture JSON ncdu")?;
    writer.write_all(b"\n")?;
    Ok(())
}

fn node_to_ncdu_value(tree: &ScanTree, id: NodeId, override_name: Option<&str>) -> Value {
    let node = &tree.nodes[id.0 as usize];
    let name = override_name
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| tree.node_name(id));
    let mut header = json!({
        "name": name,
        "asize": node.apparent_bytes,
        "dsize": node.allocated_bytes,
    });
    if node.kind == FileKind::Directory {
        // ncdu stocke la taille propre du répertoire dans son en-tête et ses enfants après.
        let mut children_vals = vec![header];
        for child_id in tree.children(id) {
            children_vals.push(node_to_ncdu_value(tree, child_id, None));
        }
        Value::Array(children_vals)
    } else {
        if node.kind == FileKind::Symlink {
            header["notreg"] = json!(true);
        }
        header
    }
}

/// Importe un JSON ncdu v1 dans un `ScanTree` (utile pour tests et interopérabilité).
pub fn import_ncdu_json(json_str: &str) -> Result<ScanTree> {
    let root_arr: Value = serde_json::from_str(json_str).context("JSON ncdu invalide")?;
    let arr = root_arr
        .as_array()
        .context("le document ncdu doit être un tableau")?;
    if arr.len() < 4 {
        bail!("tableau ncdu incomplet");
    }
    let timestamp = arr[2]
        .get("timestamp")
        .and_then(|v| v.as_i64())
        .unwrap_or_else(|| chrono::Utc::now().timestamp());

    let root_entry = &arr[3];
    let root_name = match root_entry {
        Value::Array(items) if !items.is_empty() => items[0]
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("/"),
        _ => bail!("racine ncdu absente"),
    };

    let mut tree = ScanTree::new(PathBuf::from(root_name));
    tree.scanned_at = timestamp;
    let root_id = tree.add_root(0, 0, timestamp);
    parse_ncdu_children(&mut tree, root_id, root_entry)?;
    Ok(tree)
}

fn parse_ncdu_children(tree: &mut ScanTree, dir_id: NodeId, val: &Value) -> Result<()> {
    let Some(items) = val.as_array() else {
        return Ok(());
    };
    let mut sum_alloc = 0u64;
    let mut sum_app = 0u64;
    let mut count = 0u32;

    for item in items.iter().skip(1) {
        match item {
            Value::Array(sub) if !sub.is_empty() => {
                let name = sub[0]
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("?");
                let child_id = tree.add_child(dir_id, name.as_bytes(), FileKind::Directory, 0, 0, 0);
                parse_ncdu_children(tree, child_id, item)?;
                let child_node = tree.nodes[child_id.0 as usize];
                sum_alloc = sum_alloc.saturating_add(child_node.allocated_bytes);
                sum_app = sum_app.saturating_add(child_node.apparent_bytes);
                count = count.saturating_add(child_node.entry_count.saturating_add(1));
            }
            Value::Object(obj) => {
                let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("?");
                let dsize = obj.get("dsize").and_then(|v| v.as_u64()).unwrap_or(0);
                let asize = obj.get("asize").and_then(|v| v.as_u64()).unwrap_or(0);
                let kind = if obj.get("notreg").and_then(|v| v.as_bool()).unwrap_or(false) {
                    FileKind::Symlink
                } else {
                    FileKind::File
                };
                tree.add_child(dir_id, name.as_bytes(), kind, dsize, asize, 0);
                sum_alloc = sum_alloc.saturating_add(dsize);
                sum_app = sum_app.saturating_add(asize);
                count = count.saturating_add(1);
            }
            _ => {}
        }
    }

    if let Some(dir) = tree.get_mut(dir_id) {
        dir.allocated_bytes = sum_alloc;
        dir.apparent_bytes = sum_app;
        dir.entry_count = count;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ncdu_roundtrip() {
        let mut tree = ScanTree::new(PathBuf::from("/tmp/ncdu_test"));
        let root = tree.add_root(0, 0, 10);
        let sub = tree.add_child(root, b"sub", FileKind::Directory, 0, 0, 10);
        tree.add_child(sub, b"data.bin", FileKind::File, 4096, 2048, 10);
        tree.aggregate_bottom_up();

        let mut buf = Vec::new();
        export_ncdu_json(&tree, &mut buf).unwrap();
        let json_str = String::from_utf8(buf).unwrap();

        let parsed = import_ncdu_json(&json_str).unwrap();
        assert_eq!(parsed.root_path, PathBuf::from("/tmp/ncdu_test"));
        assert_eq!(parsed.get(NodeId::ROOT).unwrap().allocated_bytes, 4096);
        assert_eq!(parsed.get(NodeId::ROOT).unwrap().apparent_bytes, 2048);
    }
}
