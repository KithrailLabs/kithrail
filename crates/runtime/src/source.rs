//! Ephemeral, node-private source navigation. A change in local authority,
//! epoch, project specification, file paths or content selects a new index.
//! Nothing is appended to project history when a person searches code.
use super::*;
use kithrail_project::{SymbolIndex, Tree, truncate};

#[derive(Default)]
pub(crate) struct Sources {
    cached: Mutex<Option<(Id, Arc<SymbolIndex>)>>,
    building: tokio::sync::Mutex<()>,
}

impl Sources {
    pub fn clear(&self) {
        self.cached.lock().take();
    }
    fn lookup(&self, key: &str) -> Option<Arc<SymbolIndex>> {
        self.cached
            .lock()
            .as_ref()
            .filter(|(k, _)| k == key)
            .map(|(_, index)| index.clone())
    }
    pub async fn index(
        &self,
        view: &View,
        tree: &Tree,
        token: &CancellationToken,
    ) -> Result<Arc<SymbolIndex>> {
        let key = digest(&(&view.project, view.epoch, SymbolIndex::key(tree)));
        if let Some(result) = self.lookup(&key) {
            return Ok(result);
        }
        let build = async {
            let _lock = self.building.lock().await;
            if let Some(result) = self.lookup(&key) {
                return Ok(result);
            }
            let index = Arc::new(SymbolIndex::build(tree).await?);
            let mut cache = self.cached.lock();
            ensure!(!token.is_cancelled(), "indexing interrupted");
            *cache = Some((key, index.clone()));
            Ok(index)
        };
        tokio::select! {
            biased;
            _=token.cancelled()=>bail!("indexing interrupted"),
            index=tokio::time::timeout(Duration::from_secs(18),build)=>index.context("code indexing timed out")?,
        }
    }
}

impl Runtime {
    pub(crate) async fn search_symbols(
        &self,
        project: &str,
        expected: Option<&str>,
        query: &str,
    ) -> Result<Value> {
        let view = self.access(project)?;
        let spec = digest(&view.spec);
        ensure!(
            expected.is_none_or(|v| v == spec) && !view.spec.repos.is_empty(),
            "choose the current pinned repository inputs"
        );
        let query = query.trim();
        ensure!(
            !query.is_empty() && query.len() <= 1024,
            "enter a short definition name"
        );
        let token = self.state.lock().configuration.child_token();
        let tree = self.inspection_tree(&view).await?;
        let index = self.sources.index(&view, &tree, &token).await?;
        let hits = index.search(query, 24);
        let mut items = Vec::new();
        let mut reader = tree.reader();
        let mut last = None::<(String, String)>;
        let mut budget = 12u64 * 1024 * 1024;
        for symbol in hits {
            let f = tree
                .files
                .get(&symbol.path)
                .context("source is unavailable")?;
            ensure!(
                f.oid == symbol.oid && !token.is_cancelled(),
                "local source permissions changed"
            );
            if last.as_ref().is_none_or(|(p, _)| p != &symbol.path) {
                if f.size > budget {
                    continue;
                }
                budget -= f.size;
                let body = String::from_utf8(reader.read(&symbol.path).await?)?;
                last = Some((symbol.path.clone(), body));
            }
            let body = &last.as_ref().context("missing excerpt")?.1;
            let mut excerpt = body
                .lines()
                .skip(symbol.line - 1)
                .take(10)
                .collect::<Vec<_>>()
                .join("\n");
            truncate(&mut excerpt, 1600);
            items.push(json!({"definition":symbol,"excerpt":excerpt}));
        }
        let current = self.access(project)?;
        ensure!(
            !token.is_cancelled()
                && current.spec == view.spec
                && current.epoch == view.epoch
                && current.snapshot == view.snapshot,
            "project or local access changed while searching"
        );
        Ok(json!({"spec":spec,"coverage":index.coverage,"items":items}))
    }
}

/// These operations inspect committed Git metadata on this computer only.
/// The signed project event contains the selected revisions, never the
/// checkout paths, filenames, or local inspection results.
impl Runtime {
    pub(crate) async fn local_revisions(
        &self,
        p: &str,
        spec: &str,
        offset: usize,
        confirm: Option<&str>,
    ) -> Result<Value> {
        let token = self.state.lock().configuration.child_token();
        let view = self.access(p)?;
        let assignment = self.assigned(&view)?;
        let charter = self.db.charter(p)?;
        let policy = charter.current();
        let node = self.db.identity().id();
        ensure!(
            policy.epoch == view.epoch
                && (policy.publisher == node || policy.owner == node)
                && !assignment.replicated_input
                && assignment.publication.is_none()
                && view.publishing().is_none()
                && !view.spec.publish,
            "use an enrolled owner or publisher with local checkouts in proposal mode"
        );
        ensure!(
            digest(&view.spec) == spec && self.db.pending(p)? == 0,
            "wait for synchronization and review the latest project settings"
        );
        let preview = tokio::select! {
            _=token.cancelled()=>bail!("local checkout settings changed"),
            result=tokio::time::timeout(Duration::from_secs(40),
                kithrail_project::compare_revisions(&view.spec,&assignment.roots,1<<40,offset))=>
                result.context("checkout comparison timed out")??,
        };
        let current = self.access(p)?;
        ensure!(
            !token.is_cancelled()
                && current.epoch == view.epoch
                && current.spec == view.spec
                && current.publishing().is_none()
                && self.db.pending(p)? == 0
                && self.assigned(&current)?.roots == assignment.roots,
            "project or checkout access changed during comparison"
        );
        let id = digest(&("local-revisions/1", p, view.epoch, spec, &preview.spec));
        if let Some(expected) = confirm {
            ensure!(
                expected == id && !preview.page.heads.is_empty(),
                "local branches moved or are already current. Compare the checkouts again"
            );
            let next = digest(&preview.spec);
            self.event(
                p,
                Action::Project {
                    spec: Box::new(preview.spec),
                    previous: Some(spec.to_owned()),
                },
            )?;
            self.interrupt_obsolete(p);
            Ok(json!({"spec":next}))
        } else {
            Ok(json!({"id":id,"page":preview.page}))
        }
    }
}
