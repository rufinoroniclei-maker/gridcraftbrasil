use super::{
    INTERFACE_SCALE_MAX, INTERFACE_SCALE_MIN, Json, Notice, NoticeKind, SaveRequest, SheetApp, UiRequest, backstage, clamp_interface_scale,
    clean_error, dialogs, formula_locale, i18n, json, now_ms, printing,
};

impl SheetApp {
    /// Runs an engine command (or a UI command) and handles UI requests it makes.
    pub fn run(&mut self, id: &str, params: Json) -> Result<Json, String> {
        // All UI entry points share this boundary: remember a border preset only
        // after the engine accepts it. Without a preset, the engine uses "bottom".
        let border_preset =
            if id == "home.borders" { Some(params.get("preset").and_then(Json::as_str).unwrap_or("bottom").to_owned()) } else { None };
        let r = self.run_command(id, params);
        if r.is_ok()
            && let Some(preset) = border_preset
        {
            self.grid.last_border = preset;
        }
        // This copy leaves the system clipboard alone: note what it holds, so Paste can tell
        // that GridCraft's copy is newer while that text is still there.
        if matches!(id, "edit.copy" | "edit.cut") && r.is_ok() {
            self.clipboard_text_at_copy = self.system_clipboard_text();
            self.cut_text = if id == "edit.cut" { self.clipboard_text_at_copy.clone() } else { None };
        }
        r
    }

    pub(super) fn run_command(&mut self, id: &str, params: Json) -> Result<Json, String> {
        let switches_window = id.starts_with("window.")
            || matches!(id, "view.newWindow" | "view.hideWindow" | "view.unhideWindow")
            || (id == "view.switchWindows" && ["window", "doc"].iter().any(|k| params.get(*k).is_some_and(|d| !d.is_null())));
        if id.starts_with("file.") || switches_window {
            self.settle_drafts()?;
        }
        if matches!(id, "file.save" | "file.saveAs" | "file.saveBytes") {
            self.store_view_state();
        }
        if let Some(refused) = dialogs::refuse_sheet_change(self, id) {
            return Err(refused);
        }
        if matches!(
            id,
            "sheet.activate"
                | "sheet.next"
                | "sheet.previous"
                | "sheet.move"
                | "sheet.hide"
                | "sheet.unhide"
                | "home.insertSheet"
                | "home.deleteSheet"
                | "edit.undo"
                | "edit.redo"
                | "object.delete"
                | "object.move"
        ) {
            self.commit_text_box_edit()?;
        }
        if let Some(r) = self.run_ui_command(id, &params) {
            return r;
        }
        if matches!(id, "file.close" | "window.close")
            && let Some(r) = crate::macro_editor::ask_before_closing(self, id, &params)
        {
            return r;
        }
        let before = self.session.active_window();
        let zoom_from = matches!(id, "view.zoom" | "view.zoom100" | "view.zoomToSelection").then(|| crate::grid::Trace::key(self));
        let mut params = params;
        if id == "view.zoomToSelection"
            && crate::grid::DISPLAY_SCALE > crate::grid::COMPACT_DISPLAY_SCALE
            && params.get("fitZoomMultiplier").is_none()
        {
            if !params.is_object() {
                params = json!({});
            }
            params["fitZoomMultiplier"] = json!(f64::from(crate::grid::COMPACT_DISPLAY_SCALE) / f64::from(crate::grid::DISPLAY_SCALE));
        }
        let r = self.session.run(id, params);
        if let Some(from) = zoom_from {
            crate::grid::Trace::keep_through_zoom(self, from);
        }
        if id.starts_with("file.") && self.session.active_window() != before {
            self.backstage = None;
        }
        self.follow_active_window();
        self.after_engine();
        if id == "formulas.autoSum"
            && let Some(ed) = self.editor.as_mut()
            && ed.text.starts_with('=')
            && ed.text.ends_with("()")
        {
            ed.caret = ed.text.chars().count().saturating_sub(1);
            ed.anchor = ed.caret;
            ed.sync_caret = true;
        }
        if id == "view.arrangeAll"
            && self.native_windows
            && let Ok(r) = &r
        {
            let arrange = r.get("arrange").and_then(Json::as_str).unwrap_or("tiled").to_string();
            let windows = r.get("windows").and_then(Json::as_array).map(|a| a.iter().filter_map(Json::as_u64).collect()).unwrap_or_default();
            self.arrange_windows = Some((arrange, windows));
        }
        if id == "insert.chart"
            && let Ok(r) = &r
            && let Some(chart) = r.get("chart").and_then(Json::as_u64).and_then(|id| u32::try_from(id).ok())
        {
            self.selected_object = Some(gridcraft_engine::model::ObjRef::new(gridcraft_engine::model::ObjKind::Chart, chart));
        }
        if id == "file.exportPdf"
            && let Ok(r) = &r
        {
            self.deliver_pdf(r);
        }
        if id == "data.circleInvalid"
            && let Ok(r) = &r
            && r.get("truncated").and_then(Json::as_bool) == Some(true)
        {
            let scan = "The scan stopped after 100,000 cell visits; some validated cells were not checked for invalid data.";
            match self.notice.as_mut() {
                Some(n) => {
                    n.text = format!("{} {scan}", n.text);
                    n.kind = NoticeKind::Warning;
                }
                None => self.notice = Some(Notice { text: scan.into(), kind: NoticeKind::Warning, action: None }),
            }
        }
        if id == "home.formatCells"
            && let Ok(r) = &r
            && let Some(warning) = r.get("warnings").and_then(|w| w.get(0)).and_then(Json::as_str)
        {
            let text = self.ui.language.tr(warning).to_string();
            match self.notice.as_mut() {
                Some(n) if n.text.contains(&text) => {}
                Some(n) => {
                    n.text = format!("{} {text}", n.text);
                    n.kind = NoticeKind::Warning;
                }
                None => self.notice = Some(Notice { text, kind: NoticeKind::Warning, action: None }),
            }
        }
        r
    }

    pub fn run_or_alert(&mut self, id: &str, params: Json) {
        if id == "file.print" {
            if self.services.print_native.is_some() {
                self.open_backstage(backstage::Page::Print);
                return;
            }
            return self.print_now(params);
        }
        if id == "file.exportPdf" && self.services.pick_save.is_some() && params.get("path").and_then(Json::as_str).is_none_or(str::is_empty) {
            return self.export_pdf_with_picker(params);
        }
        if id == "formulas.autoSum"
            && params.get("range").and_then(Json::as_str).is_none()
            && self.session.active().is_some_and(|d| d.selection.current().is_single())
        {
            return self.auto_sum_in_editor(params);
        }
        if id == "insert.recommendedCharts" && params.get("type").is_none() {
            return self.open_dialog("recommendedCharts", json!({}));
        }
        if id == "view.switchWindows" && ["window", "doc"].iter().all(|k| params.get(*k).is_none_or(Json::is_null)) {
            self.ui.ribbon_tab = "View".into();
            self.ui.ribbon_collapsed = false;
            self.open_switch_windows = true;
            return;
        }
        if id == "view.defaultZoom" && params.get("percent").is_none() {
            self.open_backstage(backstage::Page::Options);
            return;
        }
        if matches!(id, "file.save" | "file.saveAs") && self.hold_save(SaveRequest::Command { id: id.into(), params: params.clone() }) {
            return;
        }
        match self.run(id, params) {
            Err(e) if self.message.as_ref().is_some_and(|(_, m)| *m == e) => {}
            Err(e) => self.alert(e),
            Ok(_) => {}
        }
    }

    fn auto_sum_in_editor(&mut self, params: Json) {
        let mut params = if params.is_object() { params } else { json!({}) };
        if let Some(map) = params.as_object_mut() {
            map.insert("enter".into(), Json::Bool(false));
        }
        if let Err(e) = self.run("formulas.autoSum", params) {
            return self.alert(e);
        }
        if let Some(ed) = self.editor.as_mut() {
            ed.point_last_argument();
            if ed.can_point() {
                self.session.mode = gridcraft_engine::Mode::Point;
            }
        }
    }

    pub(crate) fn alert(&mut self, e: String) {
        self.follow_active_window();
        if e.contains("is not available right now") {
            self.toast = Some((e, now_ms()));
        } else {
            self.message = Some(("GridCraft".into(), clean_error(&e)));
        }
    }

    fn run_ui_command(&mut self, id: &str, p: &Json) -> Option<Result<Json, String>> {
        let r = match id {
            "ui.window.minimize" => {
                self.viewport_commands.push(egui::ViewportCommand::Minimized(true));
                Ok(Json::Null)
            }
            "ui.window.maximize" => {
                let on = p.get("on").and_then(Json::as_bool).unwrap_or(true);
                self.viewport_commands.push(egui::ViewportCommand::Maximized(on));
                Ok(Json::Null)
            }
            "ui.window.close" => {
                self.viewport_commands.push(egui::ViewportCommand::Close);
                Ok(Json::Null)
            }
            "ui.window.beginResize" => {
                let Some(direction) = p.get("direction").and_then(Json::as_str).and_then(crate::parse_resize_direction) else {
                    return Some(Err("direction must be north, south, east, west, northeast, northwest, southeast, or southwest".into()));
                };
                self.viewport_commands.push(egui::ViewportCommand::BeginResize(direction));
                Ok(Json::Null)
            }
            "app.checkForUpdates" | "help.checkForUpdates" => {
                self.check_for_updates();
                Ok(Json::Null)
            }
            "data.fromClipboard" => self.import_clipboard_text(p),
            "ui.printSettings" => printing::settings(&mut self.printing, &mut self.print_pages, p, self.services.printers.as_ref()),
            "ui.printSubmit" => {
                let mut params = p.clone();
                self.print_pages.apply(&mut params);
                self.submit_print(params)
            }
            "ui.ribbonTab" => {
                self.ui.ribbon_tab = p.get("tab").and_then(Json::as_str).unwrap_or("Home").to_string();
                Ok(Json::Null)
            }
            "view.collapseRibbon" => {
                self.ui.ribbon_collapsed = !self.ui.ribbon_collapsed;
                Ok(Json::Null)
            }
            "view.expandFormulaBar" => {
                if let Some(lines) = p.get("lines").and_then(Json::as_u64) {
                    let lines = usize::try_from(lines).unwrap_or(usize::MAX).clamp(1, crate::formula_bar::MAX_DRAG_LINES);
                    self.ui.formula_bar_expanded = lines > 1;
                    if lines > 1 {
                        self.ui.formula_bar_lines = lines;
                    }
                    Ok(json!({"on": self.ui.formula_bar_expanded, "lines": self.ui.formula_bar_lines}))
                } else {
                    self.ui.formula_bar_expanded = p.get("on").and_then(Json::as_bool).unwrap_or(!self.ui.formula_bar_expanded);
                    Ok(json!({"on": self.ui.formula_bar_expanded}))
                }
            }
            "view.darkMode" => {
                let current = if self.ui.system_theme { self.effective_dark } else { self.ui.dark };
                self.ui.dark = p.get("on").and_then(Json::as_bool).unwrap_or(!current);
                self.ui.system_theme = false;
                Ok(json!({"on": self.ui.dark}))
            }
            "view.theme" => {
                match p.get("mode").and_then(Json::as_str) {
                    Some("system") => self.ui.system_theme = true,
                    Some(mode @ ("light" | "dark")) => {
                        self.ui.dark = mode == "dark";
                        self.ui.system_theme = false;
                    }
                    _ => return Some(Err("theme mode must be system, light, or dark".into())),
                }
                Ok(json!({"mode": self.ui.theme_mode()}))
            }
            "view.animations" => {
                self.ui.animations = p.get("on").and_then(Json::as_bool).unwrap_or(!self.ui.animations);
                Ok(json!({"on": self.ui.animations}))
            }
            "options.autoComplete" => {
                self.ui.autocomplete = p.get("on").and_then(Json::as_bool).unwrap_or(!self.ui.autocomplete);
                Ok(json!({"on": self.ui.autocomplete}))
            }
            "options.editDirectlyInCells" => {
                self.ui.edit_directly_in_cells = p.get("on").and_then(Json::as_bool).unwrap_or(!self.ui.edit_directly_in_cells);
                Ok(json!({"on": self.ui.edit_directly_in_cells}))
            }
            "options.agents" => self.agents_option(p),
            "options.highlightActiveRow" => {
                self.ui.highlight_active_row = p.get("on").and_then(Json::as_bool).unwrap_or(!self.ui.highlight_active_row);
                Ok(json!({"on": self.ui.highlight_active_row}))
            }
            "options.darkSheet" => {
                self.ui.dark_sheet = p.get("on").and_then(Json::as_bool).unwrap_or(!self.ui.dark_sheet);
                Ok(json!({"on": self.ui.dark_sheet}))
            }
            "view.interfaceScale" => {
                let percent = match p.get("percent") {
                    Some(Json::String(s)) if s.eq_ignore_ascii_case("auto") => Some(100),
                    Some(v) => v.as_f64().and_then(clamp_interface_scale),
                    None => None,
                };
                match percent {
                    Some(v) => {
                        self.ui.interface_scale = v;
                        Ok(json!({"percent": v}))
                    }
                    None => Err(format!("missing `percent` ({INTERFACE_SCALE_MIN}–{INTERFACE_SCALE_MAX}, or \"auto\")")),
                }
            }
            "app.language.set" => {
                let code = p.get("language").or_else(|| p.get("code")).and_then(Json::as_str).unwrap_or("");
                match i18n::Language::parse(code) {
                    Some(l) => {
                        self.ui.language = l;
                        self.chart_cache.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
                        Ok(json!({"language": l}))
                    }
                    None => Err(format!("unknown language {code:?} (use one of {})", i18n::Language::code_list(", "))),
                }
            }
            "app.language.english" => {
                self.ui.language = i18n::Language::En;
                self.chart_cache.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
                Ok(json!({"language": i18n::Language::En}))
            }
            "app.language.japanese" => {
                self.ui.language = i18n::Language::Ja;
                self.chart_cache.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
                Ok(json!({"language": i18n::Language::Ja}))
            }
            "ui.toast" => {
                if let Some(msg) = p.get("message").and_then(Json::as_str) {
                    self.toast = Some((msg.to_string(), now_ms()));
                }
                Ok(Json::Null)
            }
            "ui.notice.dismiss" => {
                self.notice = None;
                Ok(Json::Null)
            }
            "ui.notice.action" => {
                if let Some(Notice { action: Some(cmd), .. }) = self.notice.take() {
                    return Some(self.run(&cmd, json!({})));
                }
                Ok(Json::Null)
            }
            _ => return None,
        };
        Some(r)
    }
}
