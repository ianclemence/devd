//! The screens. Each reads the shared cache and draws; none keeps its own copy
//! of devd's data.

pub mod activity;
pub mod appearance;
#[cfg(test)]
mod appearance_tests;
pub mod assistant;
pub mod browser;
pub mod compose;
pub mod device;
pub mod genui_actions;
pub mod home;
pub mod intelligence;
pub mod lists;
pub mod modal;
pub mod pages;
pub mod pane;
pub mod project;
pub mod roles;
pub mod runs;
pub mod term;
