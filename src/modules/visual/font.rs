use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    // Qt interface font (kdeglobals [General] font / qtct [Fonts]
    // general, normalized to "Name Size") paired with the GTK
    // settings.ini font; see theme.rs for the pairing format.
    let qt = crate::utils::qt_settings().font().map(str::to_string);
    let gtk = crate::utils::gtk_settings().font().map(str::to_string);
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
