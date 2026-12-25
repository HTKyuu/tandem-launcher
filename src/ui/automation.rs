//! Automations: a list of them, and one of them open.

use gpui::{Context, Div, Window, div, prelude::*};

use super::{Root, heading, nothing};

impl Root {
    pub fn draw_automation(&mut self, _: &mut Window, _: &mut Context<Root>) -> Div {
        div().child(heading("Automation")).child(nothing(
            "No automations yet",
            None,
            &self.look.page,
        ))
    }
}
