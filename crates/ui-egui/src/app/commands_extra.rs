use super::*;

impl SheetApp {
    /// Picks up requests commands made (dialogs, edit mode…).
    pub fn after_engine(&mut self) {
        self.follow_active_window();
        self.prune_selected_object();
        self.prune_views();
        for req in self.session.take_ui_requests() {
            match req {
                UiRequest::Dialog(name, params) => self.open_dialog(&name, params),
                UiRequest::Message(m) => self.message = Some(("GridCraft".into(), m)),
                UiRequest::Toast(m) => self.toast = Some((m, now_ms())),
                UiRequest::Notice(text, kind, action) => {
                    self.notice = Some(Notice {
                        text,
                        kind: if kind == "warning" { NoticeKind::Warning } else { NoticeKind::Info },
                        action,
                    });
                }
                UiRequest::Edit(text) => self.begin_edit(Some(text), false),
                UiRequest::EditBar(text) => self.begin_edit(Some(text), true),
                UiRequest::OpenBackstage(page) => {
                    if let Some(page) = backstage::Page::parse(&page) {
                        self.open_backstage(page);
                    }
                }
                UiRequest::CloseBackstage => self.backstage = None,
                UiRequest::PythonMode(on) => self.python_mode = on,
                _ => {}
            }
        }
    }

    fn agents_option(&mut self, p: &Json) -> Result<Json, String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = p;
            return Err("agents in the open window need the desktop app".into());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let agents = &mut self.agents;
            if let Some(given) = p.get("settings").or_else(|| p.get("value")) {
                let mut next = serde_json::to_value(agents.settings()).unwrap_or_else(|_| json!({}));
                if let (Some(next), Some(given)) = (next.as_object_mut(), given.as_object()) {
                    next.extend(given.clone());
                }
                let next = serde_json::from_value(next).map_err(|e| format!("bad agent setting: {e}"))?;
                agents.set(next)?;
            }
            Ok(json!({
                "settings": agents.settings(),
                "status": agents.status(),
                "allowed": agents.allowed(),
                "mcpFlag": agents.mcp_flag()
            }))
        }
    }
}
