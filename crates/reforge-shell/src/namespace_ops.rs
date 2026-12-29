//! Shell item operations, including virtual clipboard objects and PIDL rename/delete.
use super::*;

impl FileOps {
    /// Invisible-desktop fixture operations only: fail instead of showing provider UI.
    pub fn quiet_for_selftest(owner: HWND) -> Self {
        Self {
            owner,
            quiet: true,
            journal: true,
        }
    }
    pub fn delete_namespace_items(&self, ids: &[String], permanent: bool) -> Result<Vec<PathBuf>> {
        let sources = ids
            .iter()
            .map(|id| reforge_win::namespace::shell_item(id))
            .collect::<Result<Vec<_>>>()?;
        let (op, outcome) = self.operation(permanent)?;
        for source in sources {
            reforge_win::namespace::queue_delete(&op, &source)?;
        }
        self.finish(op, outcome)
    }

    pub fn rename_namespace_item(&self, id: &str, new_name: &str) -> Result<Vec<PathBuf>> {
        let source = reforge_win::namespace::shell_item(id)?;
        let (op, outcome) = self.operation(false)?;
        reforge_win::namespace::queue_rename(&op, &source, new_name)?;
        self.finish(op, outcome)
    }

    pub(super) fn transfer_namespace_data(
        &self,
        data: &IDataObject,
        dest: &Path,
        cut: bool,
    ) -> Result<Vec<PathBuf>> {
        let destination = item(dest)?;
        let dest_path = item_path(&destination)?;
        let (op, outcome) = self.operation(false)?;
        reforge_win::namespace::queue_data_transfer(&op, data, &destination, cut)?;
        Ok(self
            .finish(op, outcome)?
            .into_iter()
            .filter(|p| p.parent() == Some(dest_path.as_path()))
            .collect())
    }
}
