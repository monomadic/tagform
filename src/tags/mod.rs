pub mod atoms;
/// The generated-fixture suite (DESIGN §14). Test-only: it shells out to
/// ffmpeg to build the containers it runs on.
#[cfg(test)]
mod fixtures;
pub mod mkv;
#[cfg(test)]
pub mod native;
pub mod plan;
pub mod probe;
pub mod rename;
pub mod write;
