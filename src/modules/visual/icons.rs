use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Qt icon theme (kdeglobals [Icons] / qtct icon_theme) paired
    // with the GTK settings.ini icon theme; see theme.rs for the
    // pairing format.
    let qt = crate::utils::qt_settings().icon().map(str::to_string);
    let gtk = crate::utils::gtk_settings().icon().map(str::to_string);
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
