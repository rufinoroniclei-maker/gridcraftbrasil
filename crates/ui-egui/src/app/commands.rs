use super::{
    INTERFACE_SCALE_MAX, INTERFACE_SCALE_MIN, Json, Notice, NoticeKind, SaveRequest, SheetApp, UiRequest, backstage, clamp_interface_scale,
    clean_error, dialogs, formula_locale, i18n, json, theme,
};

// RESTORED STUB - full file needed
impl SheetApp {
    pub(super) fn handle_command(&mut self, id: &str, p: &Json) -> Option<Result<Json, String>> {
        match id {
            "options.darkSheet" => {
                self.ui.dark_sheet = p.get("on").and_then(Json::as_bool).unwrap_or(!self.ui.dark_sheet);
                Some(Ok(json!({"on": self.ui.dark_sheet})))
            }
            _ => None,
        }
    }
}
