use std::time::Duration;

const REQUIREMENTS_URL: &str = "https://raw.githubusercontent.com/FlareSolverr/FlareSolverr/refs/heads/master/requirements.txt";
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// Parses non-empty, non-comment lines from a Python `requirements.txt` body.
pub(crate) fn parse_requirements(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(ToOwned::to_owned)
        .collect()
}

/// Fetches FlareSolverr's `requirements.txt` directly via HTTPS, preserving the Go sidecar's error markers.
pub(crate) fn fetch_flaresolverr_modules() -> Vec<String> {
    let resp = match ureq::get(REQUIREMENTS_URL).timeout(FETCH_TIMEOUT).call() {
        Ok(r) => r,
        Err(_) => return vec!["error: failed to fetch".to_owned()],
    };

    match resp.into_string() {
        Ok(body) => parse_requirements(&body),
        Err(_) => vec!["error: failed to read".to_owned()],
    }
}

#[cfg(test)]
mod tests {
    use super::parse_requirements;

    #[test]
    fn parses_requirements_filtering_comments_and_blanks() {
        let sample = "\n# core deps\nselenium==4.20.0\n\n  bottle==0.12.25  \n# trailing comment\nwaitress==3.0.0\n";
        assert_eq!(
            parse_requirements(sample),
            vec!["selenium==4.20.0", "bottle==0.12.25", "waitress==3.0.0"]
        );
    }
}
