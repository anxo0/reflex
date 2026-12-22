//! El ratón de la persona en Mac. Todavía no se vigila.

use std::sync::Arc;

use anyhow::{Result, bail};

use super::Activity;

pub struct MouseWatch;

impl MouseWatch {
    pub fn start(_activity: Arc<Activity>) -> Result<Self> {
        bail!("en Mac todavía no se vigila el ratón")
    }
}
