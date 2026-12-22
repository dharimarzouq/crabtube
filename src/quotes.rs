//! A line of history under the logo, a different one each time CrabTube opens.

use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Quote {
    pub text: &'static str,
    pub who: &'static str,
    pub when: &'static str,
}

const fn q(text: &'static str, who: &'static str, when: &'static str) -> Quote {
    Quote { text, who, when }
}

/// Dates are when it was said, or for ancient lines the event or the
/// speaker's time as the sources give it. Each must fit on two lines.
pub const QUOTES: &[Quote] = &[
    q("I came, I saw, I conquered.", "Julius Caesar", "47 BC"),
    q("We shall fight on the beaches.", "Winston Churchill", "1940"),
    q("Come and take them.", "Leonidas of Sparta", "480 BC"),
    q(
        "From the heights of these pyramids, forty centuries look down on us.",
        "Napoleon Bonaparte",
        "1798",
    ),
    q("I have the heart and stomach of a king.", "Elizabeth I", "1588"),
    q("Carthage must be destroyed.", "Cato the Elder", "c. 150 BC"),
    q(
        "England expects that every man will do his duty.",
        "Horatio Nelson",
        "1805",
    ),
    q(
        "If we are victorious in one more battle with the Romans, we shall be utterly ruined.",
        "Pyrrhus of Epirus",
        "279 BC",
    ),
    q(
        "A house divided against itself cannot stand.",
        "Abraham Lincoln",
        "1858",
    ),
    q("The die is cast.", "Julius Caesar", "49 BC"),
    q(
        "Nothing except a battle lost can be half so melancholy as a battle won.",
        "Duke of Wellington",
        "1815",
    ),
    q(
        "Go tell the Spartans, stranger passing by, that here, obedient to their laws, we lie.",
        "Simonides, at Thermopylae",
        "480 BC",
    ),
    q("Give me liberty, or give me death!", "Patrick Henry", "1775"),
    q(
        "I found Rome a city of bricks and left it a city of marble.",
        "Augustus",
        "AD 14",
    ),
    q(
        "War is the continuation of policy by other means.",
        "Carl von Clausewitz",
        "1832",
    ),
    q("Fortune favours the bold.", "Virgil", "19 BC"),
    q(
        "Never in the field of human conflict was so much owed by so many to so few.",
        "Winston Churchill",
        "1940",
    ),
    q(
        "There is only one step from the sublime to the ridiculous.",
        "Napoleon Bonaparte",
        "1812",
    ),
    q("I have not yet begun to fight!", "John Paul Jones", "1779"),
    q(
        "The only thing we have to fear is fear itself.",
        "Franklin D. Roosevelt",
        "1933",
    ),
    q(
        "If I have seen further, it is by standing on the shoulders of giants.",
        "Isaac Newton",
        "1675",
    ),
];

/// This run's quote: the one after last time's, so none repeats until all
/// have been shown. The place is kept in the temp dir; without it (first run,
/// or it was cleaned up) the clock picks.
pub fn current() -> &'static Quote {
    static PICKED: OnceLock<usize> = OnceLock::new();
    let i = *PICKED.get_or_init(|| {
        let file = std::env::temp_dir().join("crabtube-quote");
        let last = std::fs::read_to_string(&file)
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok());
        let next = following(last);
        let _ = std::fs::write(&file, next.to_string());
        next
    });
    &QUOTES[i]
}

fn following(last: Option<usize>) -> usize {
    let seed = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as usize)
    };
    last.map_or_else(seed, |i| i.wrapping_add(1)) % QUOTES.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_through_all() {
        assert_eq!(following(Some(0)), 1);
        assert_eq!(following(Some(QUOTES.len() - 1)), 0);
        assert!(following(Some(usize::MAX)) < QUOTES.len());
        assert!(following(None) < QUOTES.len());
    }
}
