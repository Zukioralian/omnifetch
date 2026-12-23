use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    super::super::hardware::display::collect()
}
