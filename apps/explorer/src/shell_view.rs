//! Namespace-only state and sorting for the existing measured details view.
use super::*;

impl ListView {
    pub fn apply_namespace(
        &mut self,
        data: reforge_win::namespace::NamespaceListing,
        view: Option<&reforge_win::folder_view::FolderViewInfo>,
    ) {
        let mut listing = Listing::default();
        for item in &data.items {
            listing.push_with_times(
                &item.name.encode_utf16().collect::<Vec<_>>(),
                item.attrs,
                item.size,
                item.modified,
                item.created,
                item.accessed,
            );
        }
        self.pending_folder = None;
        self.template_key = None;
        self.tipped.borrow_mut().clear();
        self.pending_sort = None;
        self.unfiltered_folder = None;
        self.clear_column_filters();
        self.localized_names.clear();
        // A shell folder has its own columns (an archive's compressed size, a printer's status)
        // and its own default view (Tiles for Network and Applications). Windows reports both.
        self.template_columns = if reforge_win::namespace::is_recycle_bin_id(&data.target.id) {
            Some(crate::settings::ColumnId::recycle_columns())
        } else if data.writable_path.is_some() {
            None
        } else {
            view.and_then(|v| {
                let shown: Vec<_> = v
                    .columns
                    .iter()
                    .map(|c| crate::namespace_view::ViewColumnSpec {
                        property: &c.property,
                        visible: c.visible,
                        width: c.width,
                    })
                    .collect();
                let own: Vec<_> = data
                    .columns
                    .iter()
                    .map(|c| crate::namespace_view::FolderColumnSpec {
                        property: &c.property,
                        title: &c.title,
                        right: c.right,
                    })
                    .collect();
                let cols = crate::namespace_view::columns(&shown, &own);
                (cols.len() > 1).then_some(cols)
            })
        };
        self.view_default = view.map(|v| crate::namespace_view::mode(v.mode, v.icon_size));
        self.ns_new = view.map(|v| v.new_entries.clone());
        self.shell.reset_icons();
        if let Some(t) = &self.thumbs {
            t.cancel_pending();
        }
        self.icons = vec![None; listing.len()];
        self.listing = listing;
        self.invalidate_layout_caches();
        self.dir = data.writable_path.clone().unwrap_or_default();
        self.this_pc = None;
        self.search = None;
        self.namespace = Some(crate::window::places::NamespaceView::new(data));
        self.selection.clear();
        self.scroll_px = 0;
        self.scroll_x = 0;
        self.set_sort(self.sort.0, self.sort.1);
        self.refresh_row_tiles();
        self.home_filter = Default::default();
        self.take_home_defaults();
    }

    /// The lines under each name in Tiles, in display order, as the shell folder asks for them
    /// (`System.PropList.TileInfo`): the text of its own columns, the type, the size or the date.
    pub(super) fn refresh_row_tiles(&mut self) {
        let is_recent = self.is_recent();
        self.shell.row_tiles = self.namespace.as_ref().and_then(|ns| {
            let list = ns.data.tile_info.as_deref()?;
            let props: Vec<&str> = list
                .trim_start_matches("prop:")
                .split(';')
                .map(|p| p.trim_start_matches(|c: char| c.is_ascii_digit() || c == '*' || c == '~'))
                .filter(|p| !p.is_empty() && *p != "System.ItemNameDisplay")
                .collect();
            Some(
                (0..ns.data.items.len())
                    .map(|i| {
                        let row = ns.row(i);
                        props
                            .iter()
                            .filter_map(|prop| {
                                let text = match *prop {
                                    "System.ItemTypeText" => row.type_name.clone(),
                                    "System.Size" if row.has_size => {
                                        if is_recent {
                                            crate::polish::format_kb_size(row.size)
                                        } else {
                                            reforge_shell::size(row.size)
                                        }
                                    }
                                    "System.Size" => String::new(),
                                    "System.DateModified" if row.modified != 0 => {
                                        reforge_shell::date_time(row.modified)
                                    }
                                    "System.DateModified" => String::new(),
                                    other => ns
                                        .data
                                        .columns
                                        .iter()
                                        .position(|c| c.property == other)
                                        .and_then(|k| row.details.get(k).cloned())
                                        .unwrap_or_default(),
                                };
                                (!text.is_empty()).then_some(text)
                            })
                            .collect()
                    })
                    .collect(),
            )
        });
    }

    pub(super) fn sort_namespace(&mut self, column: Column, ascending: bool) -> bool {
        if let Some(shell) = &mut self.namespace {
            let selected: BTreeSet<_> =
                self.selection.rows.iter().map(|&i| shell.tags[i]).collect();
            let focus = self.selection.focus.map(|i| shell.tags[i]);
            let types: Vec<_> = shell
                .data
                .items
                .iter()
                .map(|r| match column {
                    Column::RecycleOrigin => r.details.first().cloned().unwrap_or_default(),
                    // The folder sorts by its own name for an item, which is not always the name
                    // shown (Recent shows a link as its target's name).
                    Column::Name => {
                        if r.sort_name.is_empty() {
                            r.name.clone()
                        } else {
                            r.sort_name.clone()
                        }
                    }
                    // A folder's own column sorts by its number when it has one ("2 MB" after
                    // "10 KB"), else by its text.
                    Column::Shell(_) => column
                        .shell_info()
                        .and_then(|c| {
                            shell
                                .data
                                .columns
                                .iter()
                                .position(|f| f.property == c.property)
                        })
                        .map(|k| match r.numbers.get(k).copied().flatten() {
                            Some(n) => format!("{n:020}"),
                            None => r.details.get(k).cloned().unwrap_or_default(),
                        })
                        .unwrap_or_default(),
                    _ => r.type_name.clone(),
                })
                .collect();
            if column == Column::Name && crate::nav::is_desktop_root(&shell.data.target.id) {
                self.listing.order_by_tags(&mut shell.tags, ascending);
            } else {
                self.listing.sort_with_tags(
                    column_sort_key(column),
                    ascending,
                    &mut shell.tags,
                    matches!(
                        column,
                        Column::Name
                            | Column::Type
                            | Column::RecycleType
                            | Column::RecycleOrigin
                            | Column::Shell(_)
                    )
                    .then_some(types.as_slice()),
                );
            }
            self.grid.take();
            self.grouped_details.take();
            self.grouped_grid.take();
            self.home_layout.take();
            self.gallery_layout.take();
            self.sort = (column, ascending);
            self.icons = vec![None; self.listing.len()];
            self.selection.clear();
            for (i, &tag) in shell.tags.iter().enumerate() {
                if selected.contains(&tag) {
                    self.selection.rows.insert(i);
                }
                if focus == Some(tag) {
                    self.selection.focus = Some(i);
                }
            }
            self.selection.reset_anchor();
            self.refresh_row_tiles();
            return true;
        }
        false
    }
}
