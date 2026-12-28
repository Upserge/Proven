//! What the window says about updates.

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Stage {
    /// It has not looked yet.
    #[default]
    Quiet,
    Looking,
    /// The version that is on its way.
    Installing(String),
    Newest,
    /// This version is installed, and the next window that opens is that one.
    Ready(String),
    Failed(String),
}

impl Stage {
    pub fn says(&self) -> String {
        match self {
            Self::Quiet => String::new(),
            Self::Looking => "Looking for updates".into(),
            Self::Installing(v) => format!("Installing version {v}"),
            Self::Newest => "Up to date".into(),
            Self::Ready(v) => format!("Restart to use version {v}"),
            Self::Failed(why) => format!("The update did not work. {why}"),
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self, Self::Looking | Self::Installing(_))
    }

    pub fn ready(&self) -> bool {
        matches!(self, Self::Ready(_))
    }
}
