//! Classification of arguments following an unseated `notify serve`.

#[derive(Debug, PartialEq, Eq)]
pub enum ServeCommand<'a> {
    Run,
    Status,
    Refresh,
    Install(Option<&'a str>),
    Uninstall(Option<&'a str>),
    Invalid,
}

pub fn classify<'a>(args: &[&'a str]) -> ServeCommand<'a> {
    match args {
        [] => ServeCommand::Run,
        ["status"] => ServeCommand::Status,
        ["refresh"] => ServeCommand::Refresh,
        ["install"] => ServeCommand::Install(None),
        ["install", name] => ServeCommand::Install(Some(name)),
        ["uninstall"] => ServeCommand::Uninstall(None),
        ["uninstall", name] => ServeCommand::Uninstall(Some(name)),
        _ => ServeCommand::Invalid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_existing_serve_arities() {
        assert_eq!(classify(&[]), ServeCommand::Run);
        assert_eq!(classify(&["status"]), ServeCommand::Status);
        assert_eq!(classify(&["refresh"]), ServeCommand::Refresh);
        assert_eq!(classify(&["install"]), ServeCommand::Install(None));
        assert_eq!(
            classify(&["install", "x"]),
            ServeCommand::Install(Some("x"))
        );
        assert_eq!(classify(&["uninstall"]), ServeCommand::Uninstall(None));
        assert_eq!(
            classify(&["uninstall", "x"]),
            ServeCommand::Uninstall(Some("x"))
        );
        for args in [
            &["refresh", "x"][..],
            &["status", "x"],
            &["install", "x", "y"],
            &["other"],
        ] {
            assert_eq!(classify(args), ServeCommand::Invalid);
        }
    }
}
