use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Result, VaultError};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanvasData {
    #[serde(default)]
    pub nodes: Vec<CanvasNode>,
    #[serde(default)]
    pub edges: Vec<CanvasEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum CanvasNode {
    #[serde(rename = "text")]
    Text {
        id: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        #[serde(default)]
        text: String,
        #[serde(default)]
        color: Option<String>,
    },
    #[serde(rename = "file")]
    File {
        id: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        file: String,
        #[serde(default)]
        subpath: Option<String>,
        #[serde(default)]
        color: Option<String>,
    },
    #[serde(rename = "link")]
    Link {
        id: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        url: String,
        #[serde(default)]
        color: Option<String>,
    },
    #[serde(rename = "group")]
    Group {
        id: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        background: Option<String>,
        #[serde(default)]
        background_style: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanvasEdge {
    pub id: String,
    #[serde(rename = "fromNode")]
    pub from_node: String,
    #[serde(rename = "toNode")]
    pub to_node: String,
    #[serde(rename = "fromSide", default)]
    pub from_side: Option<String>,
    #[serde(rename = "toSide", default)]
    pub to_side: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
}

impl CanvasData {
    pub fn parse(content: &str) -> Result<Self> {
        serde_json::from_str(content)
            .map_err(|e| VaultError::Config(format!("canvas parse: {e}")))
    }

    pub fn from_file(path: &Path) -> Result<Self> {
        let content = std::fs::read_to_string(path)
            .map_err(|e| VaultError::Io(e))?;
        Self::parse(&content)
    }

    pub fn file_references(&self) -> Vec<&str> {
        self.nodes.iter()
            .filter_map(|n| match n {
                CanvasNode::File { file, .. } => Some(file.as_str()),
                _ => None,
            })
            .collect()
    }

    pub fn link_urls(&self) -> Vec<&str> {
        self.nodes.iter()
            .filter_map(|n| match n {
                CanvasNode::Link { url, .. } => Some(url.as_str()),
                _ => None,
            })
            .collect()
    }

    pub fn text_nodes(&self) -> Vec<&str> {
        self.nodes.iter()
            .filter_map(|n| match n {
                CanvasNode::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    pub fn groups(&self) -> Vec<Option<&str>> {
        self.nodes.iter()
            .filter_map(|n| match n {
                CanvasNode::Group { label, .. } => Some(label.as_deref()),
                _ => None,
            })
            .collect()
    }

    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self)
            .map_err(|e| VaultError::Config(format!("canvas serialize: {e}")))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let json = self.to_json()?;
        std::fs::write(path, json).map_err(VaultError::Io)
    }

    fn next_id(&self) -> String {
        let max: u64 = self.nodes.iter()
            .filter_map(|n| n.id().parse::<u64>().ok())
            .chain(self.edges.iter().filter_map(|e| e.id.trim_start_matches('e').parse::<u64>().ok()))
            .max()
            .unwrap_or(0);
        format!("{}", max + 1)
    }

    pub fn add_text_node(&mut self, text: &str, x: f64, y: f64) -> String {
        let id = self.next_id();
        self.nodes.push(CanvasNode::Text {
            id: id.clone(), x, y, width: 250.0, height: 120.0,
            text: text.to_string(), color: None,
        });
        id
    }

    pub fn add_file_node(&mut self, file: &str, x: f64, y: f64) -> String {
        let id = self.next_id();
        self.nodes.push(CanvasNode::File {
            id: id.clone(), x, y, width: 250.0, height: 120.0,
            file: file.to_string(), subpath: None, color: None,
        });
        id
    }

    pub fn add_link_node(&mut self, url: &str, x: f64, y: f64) -> String {
        let id = self.next_id();
        self.nodes.push(CanvasNode::Link {
            id: id.clone(), x, y, width: 250.0, height: 120.0,
            url: url.to_string(), color: None,
        });
        id
    }

    pub fn add_edge(&mut self, from: &str, to: &str, label: Option<&str>) -> String {
        let id = format!("e{}", self.next_id());
        self.edges.push(CanvasEdge {
            id: id.clone(),
            from_node: from.to_string(),
            to_node: to.to_string(),
            from_side: Some("right".into()),
            to_side: Some("left".into()),
            label: label.map(String::from),
            color: None,
        });
        id
    }

    pub fn remove_node(&mut self, id: &str) {
        self.nodes.retain(|n| n.id() != id);
        self.edges.retain(|e| e.from_node != id && e.to_node != id);
    }

    pub fn remove_edge(&mut self, id: &str) {
        self.edges.retain(|e| e.id != id);
    }
}

impl CanvasNode {
    pub fn id(&self) -> &str {
        match self {
            Self::Text { id, .. }
            | Self::File { id, .. }
            | Self::Link { id, .. }
            | Self::Group { id, .. } => id,
        }
    }

    pub fn node_type(&self) -> &str {
        match self {
            Self::Text { .. } => "text",
            Self::File { .. } => "file",
            Self::Link { .. } => "link",
            Self::Group { .. } => "group",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_canvas() {
        let json = r#"{
            "nodes": [
                {"id":"1","type":"text","x":0,"y":0,"width":200,"height":100,"text":"Hello"},
                {"id":"2","type":"file","x":300,"y":0,"width":200,"height":100,"file":"notes/rust-vault.md"},
                {"id":"3","type":"link","x":600,"y":0,"width":200,"height":100,"url":"https://example.com"},
                {"id":"4","type":"group","x":-50,"y":-50,"width":700,"height":300,"label":"My Group"}
            ],
            "edges": [
                {"id":"e1","fromNode":"1","toNode":"2","fromSide":"right","toSide":"left"}
            ]
        }"#;

        let canvas = CanvasData::parse(json).unwrap();
        assert_eq!(canvas.nodes.len(), 4);
        assert_eq!(canvas.edges.len(), 1);
        assert_eq!(canvas.file_references(), vec!["notes/rust-vault.md"]);
        assert_eq!(canvas.link_urls(), vec!["https://example.com"]);
        assert_eq!(canvas.text_nodes(), vec!["Hello"]);
        assert_eq!(canvas.groups(), vec![Some("My Group")]);
    }

    #[test]
    fn empty_canvas() {
        let canvas = CanvasData::parse("{}").unwrap();
        assert!(canvas.nodes.is_empty());
        assert!(canvas.edges.is_empty());
    }

    #[test]
    fn node_accessors() {
        let json = r#"{"nodes":[{"id":"abc","type":"text","x":0,"y":0,"width":100,"height":50,"text":"hi"}],"edges":[]}"#;
        let canvas = CanvasData::parse(json).unwrap();
        assert_eq!(canvas.nodes[0].id(), "abc");
        assert_eq!(canvas.nodes[0].node_type(), "text");
    }
}
