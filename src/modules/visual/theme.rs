use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Qt side from the shared qt_settings snapshot (kdeglobals /
    // qt5ct / qt6ct), GTK side from GTK_THEME or the shared
    // settings.ini snapshot. Differing sides are tagged
    // ("Breeze [Qt], WhiteSur-Dark [GTK]"); a single side or
    // agreeing sides print the plain name. An empty GTK_THEME is
    // treated as unset (it used to print an empty Theme line).
    let qt = crate::utils::qt_settings().theme().map(str::to_string);
    let gtk = crate::utils::env_trimmed_str(c"GTK_THEME")
        .map(str::to_string)
        .or_else(|| crate::utils::gtk_settings().theme().map(str::to_string));
    let display = crate::utils::toolkit_pair(qt.as_deref(), gtk.as_deref())?;
    let mut vars = HashMap::with_capacity(4);
    vars.insert("name".into(), display.clone());
    vars.insert("n".into(), display.clone());
    if let Some(qt) = qt {
        vars.insert("qt".into(), qt);
    }
    if let Some(gtk) = gtk {
        vars.insert("gtk".into(), gtk);
    }
    Some((display, vars))
}
