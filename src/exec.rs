// SPDX-License-Identifier: GPL-3.0-or-later
//! Editing `Exec=/usr/bin/env A=1 B=2 cmd args` lines and Faugus launch arguments.

use crate::gpu::{Env, is_gpu_var};
use std::collections::HashMap;

/// `NAME=value` with no spaces, NAME a valid shell identifier.
pub fn is_assignment(tok: &str) -> bool {
    let Some((k, _)) = tok.split_once('=') else {
        return false;
    };
    let mut chars = k.chars();
    matches!(chars.next(), Some(c) if c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

pub struct SplitExec {
    pub env: Vec<(String, String)>,
    pub cmd: String,
}

pub fn split_exec(line: &str) -> SplitExec {
    let toks: Vec<&str> = line.split(' ').collect();
    if matches!(toks.first(), Some(&("env" | "/usr/bin/env" | "/bin/env"))) {
        let n = toks[1..].iter().take_while(|t| is_assignment(t)).count();
        if n > 0 {
            let env = toks[1..=n]
                .iter()
                .map(|t| {
                    let (k, v) = t.split_once('=').unwrap();
                    (k.to_string(), v.to_string())
                })
                .collect();
            return SplitExec {
                env,
                cmd: toks[n + 1..].join(" "),
            };
        }
        // "env" with options or no assignments: leave it alone (we chain our own env in front)
    }
    SplitExec {
        env: vec![],
        cmd: line.to_string(),
    }
}

pub fn env_map(line: &str) -> HashMap<String, String> {
    split_exec(line).env.into_iter().collect()
}

pub fn build_exec(line: &str, new_env: &Env) -> String {
    let s = split_exec(line);
    let pairs: Vec<String> = s
        .env
        .iter()
        .filter(|(k, _)| !is_gpu_var(k))
        .chain(new_env.iter())
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    if pairs.is_empty() {
        s.cmd
    } else {
        format!("/usr/bin/env {} {}", pairs.join(" "), s.cmd)
    }
}

pub fn args_env(args: &str) -> HashMap<String, String> {
    args.split_whitespace()
        .filter(|t| is_assignment(t))
        .filter_map(|t| {
            t.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
        })
        .collect()
}

/// Replace the GPU variables in a launch-arguments string, keeping everything else.
pub fn build_args(args: &str, new_env: &Env) -> String {
    let rest = args
        .split_whitespace()
        .filter(|t| !(is_assignment(t) && is_gpu_var(t.split_once('=').unwrap().0)));
    new_env
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .chain(rest.map(String::from))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(pairs: &[(&str, &str)]) -> Env {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn split() {
        let s = split_exec("/usr/bin/env A=1 B=x/y foo --bar %U");
        assert_eq!(s.env, e(&[("A", "1"), ("B", "x/y")]));
        assert_eq!(s.cmd, "foo --bar %U");
        assert_eq!(split_exec("foo %U").cmd, "foo %U");
        let s = split_exec("env -u X foo");
        assert!(s.env.is_empty());
        assert_eq!(s.cmd, "env -u X foo");
    }

    #[test]
    fn keeps_foreign_vars() {
        let out = build_exec(
            "env BAMF_DESKTOP_FILE_HINT=/x.desktop DRI_PRIME=1 /snap/bin/app %U",
            &e(&[("DRI_PRIME", "0")]),
        );
        assert_eq!(
            out,
            "/usr/bin/env BAMF_DESKTOP_FILE_HINT=/x.desktop DRI_PRIME=0 /snap/bin/app %U"
        );
    }

    #[test]
    fn auto_strips() {
        assert_eq!(
            build_exec(
                "/usr/bin/env __GLX_VENDOR_LIBRARY_NAME=mesa foo %F",
                &vec![]
            ),
            "foo %F"
        );
    }

    #[test]
    fn idempotent() {
        let env = e(&[
            ("__NV_PRIME_RENDER_OFFLOAD", "1"),
            ("__GLX_VENDOR_LIBRARY_NAME", "nvidia"),
        ]);
        let once = build_exec("foo", &env);
        assert_eq!(build_exec(&once, &env), once);
    }

    #[test]
    fn env_with_options_is_chained() {
        assert_eq!(
            build_exec("env -u X foo", &e(&[("DRI_PRIME", "1")])),
            "/usr/bin/env DRI_PRIME=1 env -u X foo"
        );
    }

    #[test]
    fn assignment_rules() {
        assert!(is_assignment("A_1=x") && is_assignment("_X=") && !is_assignment("1A=x"));
        assert!(!is_assignment("--flag=x") && !is_assignment("noequals"));
    }

    #[test]
    fn launch_args() {
        let out = build_args(
            "PROTON_LOG=1 DRI_PRIME=1 %command%",
            &e(&[("DRI_PRIME", "0")]),
        );
        assert_eq!(out, "DRI_PRIME=0 PROTON_LOG=1 %command%");
        assert_eq!(build_args(&out, &vec![]), "PROTON_LOG=1 %command%");
        assert_eq!(args_env("A=1 b c=2")["c"], "2");
    }
}
