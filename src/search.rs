use std::path::{Path, PathBuf};
use crate::SlashPath;

use tantivy::collector::TopDocs;
use tantivy::query::QueryParser;
use tantivy::schema::*;
use tantivy::{doc, Index, IndexWriter, ReloadPolicy};

use crate::error::Result;

/// Full-text search engine. Mirrors Rust Vault's search scopes:
/// content, filename, filepath, tag, propertyName.
pub struct SearchEngine {
    index: Index,
    _schema: Schema,
    f_path: Field,
    f_filename: Field,
    f_content: Field,
    f_tags: Field,
}

impl SearchEngine {
    pub fn new() -> Result<Self> {
        let mut schema_builder = Schema::builder();
        let f_path = schema_builder.add_text_field("path", STRING | STORED);
        let f_filename = schema_builder.add_text_field("filename", TEXT | STORED);
        let f_content = schema_builder.add_text_field("content", TEXT);
        let f_tags = schema_builder.add_text_field("tags", TEXT | STORED);
        let schema = schema_builder.build();

        let index = Index::create_in_ram(schema.clone());

        Ok(Self { index, _schema: schema, f_path, f_filename, f_content, f_tags })
    }

    pub fn index_file(&self, writer: &IndexWriter, path: &Path, content: &str, tags: &[String]) {
        let filename = path.file_name()
            .map(|n| n.to_slash_lossy().to_string())
            .unwrap_or_default();
        let tags_str = tags.join(" ");

        writer.add_document(doc!(
            self.f_path => path.to_slash_lossy().to_string(),
            self.f_filename => filename,
            self.f_content => content,
            self.f_tags => tags_str,
        )).ok();
    }

    pub fn writer(&self) -> Result<IndexWriter> {
        self.index.writer(50_000_000)
            .map_err(|e| crate::error::VaultError::Config(e.to_string()))
    }

    pub fn search(&self, query_str: &str, limit: usize) -> Result<Vec<SearchResult>> {
        let reader = self.index.reader_builder()
            .reload_policy(ReloadPolicy::OnCommitWithDelay)
            .try_into()
            .map_err(|e| crate::error::VaultError::Config(format!("{e}")))?;

        let searcher = reader.searcher();
        let query_parser = QueryParser::for_index(
            &self.index,
            vec![self.f_content, self.f_filename, self.f_tags],
        );

        let query = query_parser.parse_query(query_str)
            .map_err(|e| crate::error::VaultError::Config(format!("{e}")))?;

        let top_docs = searcher.search(&query, &TopDocs::with_limit(limit))
            .map_err(|e| crate::error::VaultError::Config(format!("{e}")))?;

        let mut results = Vec::new();
        for (_score, doc_addr) in top_docs {
            let doc: TantivyDocument = searcher.doc(doc_addr)
                .map_err(|e| crate::error::VaultError::Config(format!("{e}")))?;

            let path = doc.get_first(self.f_path)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            results.push(SearchResult {
                path: PathBuf::from(path),
                score: _score,
            });
        }

        Ok(results)
    }
}

#[derive(Debug)]
pub struct SearchResult {
    pub path: PathBuf,
    pub score: f32,
}
