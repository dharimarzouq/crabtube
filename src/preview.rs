//! Preview commands fzf runs for the highlighted row.

/// Renders the thumbnail with chafa, then the metadata below.
/// Fields (tab-delimited rows): 1 idx, 2 title, 3 thumb, 4 duration,
/// 5 author, 6 views, 7 published. fzf shell-quotes every placeholder.
const SEARCH_PREVIEW_SCRIPT: &str = r#"thumb="$1"
w=$FZF_PREVIEW_COLUMNS
h=$((FZF_PREVIEW_LINES - 5))
if [ -s "$thumb" ] && [ -f "$thumb" ]; then
  chafa --align=left,top --size=${w}x${h} "$thumb" 2>/dev/null
fi
echo
printf '%s\n' "$2"
printf '%s\n' "$3"
printf '%s · %s · %s\n' "$4" "$5" "$6""#;

/// Shows the thumbnail yt-dlp saved next to a download. The downloads
/// directory is exported through the environment instead of being spliced
/// into the command, so odd characters in paths are harmless.
const DOWNLOADS_PREVIEW_SCRIPT: &str = r#"file="$1"
thumb="$CRABTUBE_DIR/${file%.*}.jpg"
w=$FZF_PREVIEW_COLUMNS
h=$((FZF_PREVIEW_LINES - 3))
if [ -f "$thumb" ]; then
  chafa --align=left,top --size=${w}x${h} "$thumb" 2>/dev/null
fi
echo
printf '%s\n' "$file""#;

fn sh_quote(script: &str) -> String {
    format!("'{}'", script.replace('\'', r"'\''"))
}

pub fn search_cmd() -> String {
    format!(
        "sh -c {} sh {{3}} {{2}} {{5}} {{4}} {{7}} {{6}}",
        sh_quote(SEARCH_PREVIEW_SCRIPT)
    )
}

pub fn downloads_cmd() -> String {
    format!("sh -c {} sh {{}}", sh_quote(DOWNLOADS_PREVIEW_SCRIPT))
}

#[cfg(test)]
mod tests {
    #[test]
    fn placeholders_follow_script() {
        assert!(super::search_cmd().ends_with("' sh {3} {2} {5} {4} {7} {6}"));
        assert!(super::downloads_cmd().ends_with("' sh {}"));
    }
}
