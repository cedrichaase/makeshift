use crate::reference::CliResult;
use crate::report::Reporter;

pub fn explain(_args: &[String], _reporter: &mut Reporter) -> CliResult<bool> {
    crate::reference::usage("explain: not yet")
}
