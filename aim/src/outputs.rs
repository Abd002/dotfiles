//! Which screen the game lives on: "the main screen, whatever it is".

#[derive(Clone, Debug)]
pub struct Candidate {
    pub name: String,
    pub size: (i32, i32),
    /// millihertz
    pub refresh: i32,
}

/// Built-in laptop panels; anything else counts as an external monitor.
fn is_builtin(name: &str) -> bool {
    ["eDP", "LVDS", "DSI"].iter().any(|p| name.starts_with(p))
}

/// `preference` is "auto" or an output name such as "HDMI-A-1".
/// A named output that is not connected falls back to the automatic choice.
pub fn choose(cands: &[Candidate], preference: &str) -> Option<usize> {
    if preference != "auto" {
        if let Some(i) = cands.iter().position(|c| c.name == preference) {
            return Some(i);
        }
    }
    (0..cands.len()).max_by_key(|&i| {
        let c = &cands[i];
        (!is_builtin(&c.name), c.size.0 as i64 * c.size.1 as i64, c.refresh)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str, w: i32, h: i32, hz: i32) -> Candidate {
        Candidate { name: name.into(), size: (w, h), refresh: hz * 1000 }
    }

    #[test]
    fn picks_the_main_screen() {
        let laptop = c("eDP-1", 1920, 1080, 120);
        let lg = c("HDMI-A-1", 1920, 1080, 144);
        assert_eq!(choose(&[laptop.clone()], "auto"), Some(0), "laptop only");
        assert_eq!(choose(&[lg.clone()], "auto"), Some(0), "LG only");
        assert_eq!(choose(&[laptop.clone(), lg.clone()], "auto"), Some(1), "external wins");
        assert_eq!(choose(&[lg.clone(), laptop.clone()], "auto"), Some(0));
        assert_eq!(choose(&[laptop.clone(), lg.clone()], "eDP-1"), Some(0), "fixed name");
        assert_eq!(choose(&[laptop.clone(), lg.clone()], "DP-3"), Some(1), "missing name falls back");
        assert_eq!(choose(&[], "auto"), None);
        let big = c("DP-1", 2560, 1440, 60);
        assert_eq!(choose(&[lg, big], "auto"), Some(1), "larger external wins");
    }
}
