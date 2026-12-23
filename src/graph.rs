use std::collections::HashMap;
use std::path::{Path, PathBuf};
use crate::SlashPath;

use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::dot::{Dot, Config};

use crate::metadata::MetadataCache;

pub struct VaultGraph {
    pub graph: DiGraph<PathBuf, u32>,
    node_map: HashMap<PathBuf, NodeIndex>,
}

impl VaultGraph {
    pub fn from_metadata(metadata: &MetadataCache) -> Self {
        let mut graph = DiGraph::new();
        let mut node_map = HashMap::new();

        for path in metadata.file_cache.keys() {
            let idx = graph.add_node(path.clone());
            node_map.insert(path.clone(), idx);
        }

        for (src, dests) in &metadata.resolved_links {
            let Some(&src_idx) = node_map.get(src) else { continue };
            for (dest, &count) in dests {
                let Some(&dest_idx) = node_map.get(dest) else { continue };
                graph.add_edge(src_idx, dest_idx, count);
            }
        }

        Self { graph, node_map }
    }

    pub fn node_count(&self) -> usize {
        self.graph.node_count()
    }

    pub fn edge_count(&self) -> usize {
        self.graph.edge_count()
    }

    pub fn to_dot(&self) -> String {
        format!("{:?}", Dot::with_config(&self.graph, &[Config::EdgeNoLabel]))
    }

    pub fn to_json(&self) -> String {
        let nodes: Vec<_> = self.graph.node_indices()
            .map(|i| {
                let path = &self.graph[i];
                serde_json::json!({
                    "id": path.to_slash_lossy(),
                    "label": path.file_stem()
                        .map(|s| s.to_slash_lossy().to_string())
                        .unwrap_or_default(),
                })
            })
            .collect();

        let edges: Vec<_> = self.graph.edge_indices()
            .filter_map(|e| {
                let (src, tgt) = self.graph.edge_endpoints(e)?;
                let weight = self.graph[e];
                Some(serde_json::json!({
                    "source": self.graph[src].to_slash_lossy(),
                    "target": self.graph[tgt].to_slash_lossy(),
                    "weight": weight,
                }))
            })
            .collect();

        serde_json::json!({
            "nodes": nodes,
            "edges": edges,
        }).to_string()
    }

    pub fn neighbors(&self, path: &Path) -> Vec<(&PathBuf, u32)> {
        let Some(&idx) = self.node_map.get(path) else { return vec![] };
        self.graph.neighbors(idx)
            .filter_map(|n| {
                let edge = self.graph.find_edge(idx, n)?;
                Some((&self.graph[n], self.graph[edge]))
            })
            .collect()
    }

    pub fn connected_components(&self) -> usize {
        petgraph::algo::connected_components(&self.graph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_from_metadata() {
        let mut cache = MetadataCache::new();
        cache.file_lookup.add(PathBuf::from("a.md"));
        cache.file_lookup.add(PathBuf::from("b.md"));
        cache.file_lookup.add(PathBuf::from("c.md"));

        cache.compute_metadata(Path::new("a.md"), "[[b]] and [[c]]");
        cache.compute_metadata(Path::new("b.md"), "[[a]]");
        cache.compute_metadata(Path::new("c.md"), "no links");

        cache.resolve_links(Path::new("a.md"));
        cache.resolve_links(Path::new("b.md"));
        cache.resolve_links(Path::new("c.md"));

        let g = VaultGraph::from_metadata(&cache);
        assert_eq!(g.node_count(), 3);
        assert_eq!(g.edge_count(), 3);
        assert_eq!(g.connected_components(), 1);
    }

    #[test]
    fn dot_output() {
        let mut cache = MetadataCache::new();
        cache.file_lookup.add(PathBuf::from("x.md"));
        cache.file_lookup.add(PathBuf::from("y.md"));
        cache.compute_metadata(Path::new("x.md"), "[[y]]");
        cache.resolve_links(Path::new("x.md"));

        let g = VaultGraph::from_metadata(&cache);
        let dot = g.to_dot();
        assert!(dot.contains("digraph"));
        assert!(dot.contains("x.md"));
    }

    #[test]
    fn json_output() {
        let mut cache = MetadataCache::new();
        cache.file_lookup.add(PathBuf::from("a.md"));
        cache.file_lookup.add(PathBuf::from("b.md"));
        cache.compute_metadata(Path::new("a.md"), "[[b]]");
        cache.compute_metadata(Path::new("b.md"), "");
        cache.resolve_links(Path::new("a.md"));

        let g = VaultGraph::from_metadata(&cache);
        let json = g.to_json();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["nodes"].as_array().unwrap().len(), 2);
        assert_eq!(parsed["edges"].as_array().unwrap().len(), 1);
    }
}
