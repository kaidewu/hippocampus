use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Instant;

use uuid::Uuid;

use super::library::{LibraryService, log};
use super::memory::ServiceError;
use crate::domain::handle::render;
use crate::domain::{HandleKind, shortest_unique_len};
use crate::schemas::{GraphLink, GraphNode, GraphRelation, GraphResponse, LinkDir};
use crate::storage::{GraphRows, PageAt};

const GRAPH_CAP: usize = 1000;

impl LibraryService {
    pub async fn graph(&self) -> Result<GraphResponse, ServiceError> {
        let started = Instant::now();
        let rows = self.storage.graph_rows().await?;
        let graph = build_graph(rows, GRAPH_CAP);
        log("graph", graph.nodes.len(), 0, &PageAt::First, started);
        Ok(graph)
    }
}

fn build_graph(rows: GraphRows, cap: usize) -> GraphResponse {
    let total = rows.nodes.len() as u64;
    let mut degree: HashMap<Uuid, u32> = rows.nodes.iter().map(|r| (r.node.id, 0)).collect();
    let mut live_edges = Vec::new();
    for e in &rows.edges {
        if e.src == e.dst || !degree.contains_key(&e.src) || !degree.contains_key(&e.dst) {
            continue;
        }
        for id in [e.src, e.dst] {
            *degree.entry(id).or_default() += 1;
        }
        live_edges.push(e);
    }
    let mut ranked: Vec<_> = rows.nodes.into_iter().collect();
    ranked.sort_by(|a, b| {
        degree[&b.node.id]
            .cmp(&degree[&a.node.id])
            .then_with(|| a.node.handle_key.cmp(&b.node.handle_key))
    });
    ranked.truncate(cap);
    let handles: HashMap<Uuid, String> = ranked
        .iter()
        .map(|r| {
            let len = shortest_unique_len(
                &r.node.handle_key,
                r.prev_handle.as_deref(),
                r.next_handle.as_deref(),
            );
            (r.node.id, render(HandleKind::Node, &r.node.handle_key, len))
        })
        .collect();
    let mut links: BTreeMap<(String, String), BTreeSet<(&str, LinkDir)>> = BTreeMap::new();
    for e in live_edges {
        let (Some(src), Some(dst)) = (handles.get(&e.src), handles.get(&e.dst)) else {
            continue;
        };
        let (pair, dir) = if src <= dst {
            ((src.clone(), dst.clone()), LinkDir::Out)
        } else {
            ((dst.clone(), src.clone()), LinkDir::In)
        };
        links.entry(pair).or_default().insert((&e.edge_type, dir));
    }
    GraphResponse {
        nodes: ranked
            .into_iter()
            .map(|r| GraphNode {
                handle: handles[&r.node.id].clone(),
                name: r.node.name,
                node_type: r.node.node_type,
                degree: degree[&r.node.id],
            })
            .collect(),
        links: links
            .into_iter()
            .map(|((source, target), relations)| GraphLink {
                source,
                target,
                relations: relations
                    .into_iter()
                    .map(|(edge_type, dir)| GraphRelation {
                        dir,
                        edge_type: edge_type.to_owned(),
                    })
                    .collect(),
            })
            .collect(),
        total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::NodeType;
    use crate::storage::{GraphEdgeRow, GraphNodeRow, NodeRef};

    fn row(n: u128) -> GraphNodeRow {
        GraphNodeRow {
            node: NodeRef {
                id: Uuid::from_u128(n),
                handle_key: format!("{n:x}{:0<15}", ""),
                node_type: NodeType::Theme,
                name: format!("N{n}"),
            },
            prev_handle: None,
            next_handle: None,
        }
    }

    fn edge(a: u128, b: u128) -> GraphEdgeRow {
        typed(a, b, "related_to")
    }

    fn typed(a: u128, b: u128, edge_type: &str) -> GraphEdgeRow {
        GraphEdgeRow {
            src: Uuid::from_u128(a),
            dst: Uuid::from_u128(b),
            edge_type: edge_type.into(),
        }
    }

    fn relations(g: &GraphResponse) -> Vec<Vec<(LinkDir, &str)>> {
        g.links
            .iter()
            .map(|l| {
                l.relations
                    .iter()
                    .map(|r| (r.dir, r.edge_type.as_str()))
                    .collect()
            })
            .collect()
    }

    fn rows(nodes: u128, edges: Vec<GraphEdgeRow>) -> GraphRows {
        GraphRows {
            nodes: (1..=nodes).map(row).collect(),
            edges,
        }
    }

    fn degrees(g: &GraphResponse) -> Vec<(String, u32)> {
        g.nodes.iter().map(|n| (n.name.clone(), n.degree)).collect()
    }

    #[test]
    fn degree_counts_every_edge() {
        let g = build_graph(rows(3, vec![edge(1, 2), edge(2, 1), edge(2, 3)]), 10);
        assert_eq!(
            degrees(&g),
            [("N2".into(), 3), ("N1".into(), 2), ("N3".into(), 1)]
        );
        assert_eq!(g.links.len(), 2);
    }

    #[test]
    fn cap_keeps_most_connected() {
        let g = build_graph(rows(4, vec![edge(3, 4)]), 2);
        assert_eq!(degrees(&g), [("N3".into(), 1), ("N4".into(), 1)]);
        assert_eq!(g.total, 4);
    }

    #[test]
    fn links_drop_cut_nodes() {
        let g = build_graph(rows(3, vec![edge(1, 2), edge(1, 3), edge(2, 3)]), 2);
        assert_eq!(g.nodes.len(), 2);
        assert_eq!(g.links.len(), 1);
    }

    #[test]
    fn self_loop_and_unknown_endpoint_ignored() {
        let g = build_graph(rows(2, vec![edge(1, 1), edge(1, 9), edge(1, 2)]), 10);
        assert_eq!(degrees(&g), [("N1".into(), 1), ("N2".into(), 1)]);
        assert_eq!(g.links.len(), 1);
    }

    #[test]
    fn total_counts_all() {
        let g = build_graph(rows(5, vec![]), 2);
        assert_eq!((g.nodes.len(), g.total), (2, 5));
    }

    #[test]
    fn direction_is_seen_from_the_source() {
        let g = build_graph(rows(2, vec![edge(2, 1)]), 10);
        assert_eq!(relations(&g), [[(LinkDir::In, "related_to")]]);
    }

    #[test]
    fn pair_keeps_every_relation_once_and_sorted() {
        let edges = vec![
            typed(2, 1, "related_to"),
            typed(1, 2, "related_to"),
            typed(2, 1, "friend_of"),
            typed(1, 2, "related_to"),
        ];
        let g = build_graph(rows(2, edges), 10);
        assert_eq!(
            relations(&g),
            [[
                (LinkDir::In, "friend_of"),
                (LinkDir::Out, "related_to"),
                (LinkDir::In, "related_to"),
            ]]
        );
        assert_eq!(degrees(&g), [("N1".into(), 4), ("N2".into(), 4)]);
    }

    #[test]
    fn cut_page_takes_its_relations() {
        let edges = vec![edge(1, 2), typed(1, 3, "friend_of"), edge(2, 1)];
        let g = build_graph(rows(3, edges), 2);
        assert_eq!(
            relations(&g),
            [[(LinkDir::Out, "related_to"), (LinkDir::In, "related_to")]]
        );
    }
}
