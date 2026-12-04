#[cfg(not(unix))]
compile_error!("nunc requires a Unix filesystem and POSIX FIFOs");

mod chunk;
pub mod cli;
mod diff;
mod documents;
mod duplicates;
pub mod entries;
mod feedback;
pub mod fifo;
mod forget;
mod fs;
mod git;
mod index;
mod ledger;
#[cfg(all(test, target_os = "linux"))]
mod microbench;
mod model;
mod profile;
mod protocol;
mod reindex_progress;
pub mod repo;
mod search;
mod search_socket;
mod short;
mod timeline;
mod topics;
mod vectors;
mod watch;
