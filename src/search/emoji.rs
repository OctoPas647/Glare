//! Emoji search: `emoji heart`, `:fire`, `emoji laugh`. Enter pastes into the app you came from.

/// (emoji, keywords — first word is the name)
const EMOJI: &[(&str, &str)] = &[
    ("😀", "grinning smile happy"),
    ("😃", "smiley happy joy"),
    ("😄", "smile happy laugh"),
    ("😁", "grin beaming"),
    ("😆", "laughing lol"),
    ("😅", "sweat smile relief"),
    ("🤣", "rofl rolling laughing"),
    ("😂", "joy tears laughing lol"),
    ("🙂", "slight smile"),
    ("🙃", "upside down"),
    ("😉", "wink"),
    ("😊", "blush smile happy"),
    ("😇", "innocent halo angel"),
    ("🥰", "love hearts face adore"),
    ("😍", "heart-eyes love adore eyes"),
    ("🤩", "star struck wow"),
    ("😘", "kiss blow"),
    ("😋", "yum tasty delicious"),
    ("😛", "tongue"),
    ("😜", "wink tongue crazy"),
    ("🤪", "zany crazy goofy"),
    ("🤑", "money mouth rich"),
    ("🤗", "hug hugging"),
    ("🤭", "giggle oops hand over mouth"),
    ("🤫", "shush quiet secret"),
    ("🤔", "thinking hmm think"),
    ("🤐", "zipper mouth"),
    ("🤨", "raised eyebrow suspicious"),
    ("😐", "neutral meh"),
    ("😑", "expressionless"),
    ("😶", "no mouth speechless"),
    ("😏", "smirk"),
    ("😒", "unamused annoyed"),
    ("🙄", "eye roll"),
    ("😬", "grimace awkward"),
    ("😌", "relieved calm"),
    ("😔", "pensive sad"),
    ("😪", "sleepy"),
    ("😴", "sleeping zzz tired"),
    ("😷", "mask sick"),
    ("🤒", "thermometer sick fever"),
    ("🤢", "nauseated sick gross"),
    ("🤮", "vomit puke"),
    ("🥵", "hot sweating heat"),
    ("🥶", "cold freezing"),
    ("🥴", "woozy drunk dizzy"),
    ("😵", "dizzy knocked out"),
    ("🤯", "mind blown exploding head"),
    ("🤠", "cowboy"),
    ("🥳", "party celebrate birthday"),
    ("😎", "sunglasses cool"),
    ("🤓", "nerd glasses"),
    ("🧐", "monocle curious"),
    ("😕", "confused"),
    ("😟", "worried"),
    ("🙁", "frown sad"),
    ("😮", "open mouth surprised wow"),
    ("😲", "astonished shocked"),
    ("😳", "flushed embarrassed"),
    ("🥺", "pleading puppy eyes please"),
    ("😢", "cry sad tear"),
    ("😭", "sob crying loudly"),
    ("😱", "scream fear"),
    ("😤", "triumph steam angry"),
    ("😡", "rage angry mad"),
    ("😠", "angry mad"),
    ("🤬", "cursing swearing"),
    ("💀", "skull dead"),
    ("💩", "poop"),
    ("🤡", "clown"),
    ("👻", "ghost boo"),
    ("👽", "alien"),
    ("🤖", "robot bot"),
    ("😺", "cat smile"),
    ("👋", "wave hello hi bye"),
    ("🤚", "raised back of hand"),
    ("✋", "hand stop high five"),
    ("👌", "ok okay perfect"),
    ("🤌", "pinched fingers italian"),
    ("✌️", "victory peace"),
    ("🤞", "crossed fingers luck"),
    ("🤟", "love you gesture"),
    ("🤘", "rock on horns metal"),
    ("👈", "point left"),
    ("👉", "point right"),
    ("👆", "point up"),
    ("👇", "point down"),
    ("☝️", "index up one"),
    ("👍", "thumbs up like yes good"),
    ("👎", "thumbs down dislike no bad"),
    ("✊", "fist raised"),
    ("👊", "punch fist bump"),
    ("👏", "clap applause bravo"),
    ("🙌", "raising hands hooray"),
    ("🙏", "pray please thanks folded hands"),
    ("🤝", "handshake deal agree"),
    ("💪", "muscle strong flex gym"),
    ("🧠", "brain smart"),
    ("👀", "eyes look"),
    ("👁️", "eye"),
    ("💋", "kiss lips"),
    ("❤️", "heart love red"),
    ("🧡", "orange heart"),
    ("💛", "yellow heart"),
    ("💚", "green heart"),
    ("💙", "blue heart"),
    ("💜", "purple heart"),
    ("🖤", "black heart"),
    ("🤍", "white heart"),
    ("💔", "broken heart"),
    ("💕", "two hearts love"),
    ("💖", "sparkling heart"),
    ("💯", "hundred perfect score"),
    ("💥", "boom collision"),
    ("💫", "dizzy star"),
    ("💦", "sweat droplets water"),
    ("💨", "dash fast wind"),
    ("💬", "speech bubble chat"),
    ("💤", "zzz sleep"),
    ("🔥", "fire hot lit flame"),
    ("✨", "sparkles magic"),
    ("⭐", "star"),
    ("🌟", "glowing star"),
    ("⚡", "lightning zap energy"),
    ("☀️", "sun sunny"),
    ("🌙", "moon night"),
    ("☁️", "cloud"),
    ("🌧️", "rain"),
    ("❄️", "snowflake snow cold"),
    ("🌈", "rainbow"),
    ("🌊", "wave ocean sea"),
    ("🌸", "cherry blossom flower"),
    ("🌹", "rose flower"),
    ("🌻", "sunflower"),
    ("🌲", "tree evergreen"),
    ("🍀", "four leaf clover luck"),
    ("🐶", "dog puppy"),
    ("🐱", "cat kitten"),
    ("🐭", "mouse"),
    ("🐰", "rabbit bunny"),
    ("🦊", "fox"),
    ("🐻", "bear"),
    ("🐼", "panda"),
    ("🐵", "monkey"),
    ("🦁", "lion"),
    ("🐸", "frog"),
    ("🐍", "snake"),
    ("🦄", "unicorn"),
    ("🐝", "bee"),
    ("🦋", "butterfly"),
    ("🐢", "turtle slow"),
    ("🐙", "octopus"),
    ("🍎", "apple red fruit"),
    ("🍌", "banana"),
    ("🍓", "strawberry"),
    ("🍉", "watermelon"),
    ("🍕", "pizza"),
    ("🍔", "burger hamburger"),
    ("🍟", "fries"),
    ("🌮", "taco"),
    ("🍣", "sushi"),
    ("🍜", "ramen noodles"),
    ("🍰", "cake"),
    ("🎂", "birthday cake"),
    ("🍫", "chocolate"),
    ("🍿", "popcorn"),
    ("☕", "coffee tea hot"),
    ("🍺", "beer"),
    ("🍷", "wine"),
    ("🥂", "cheers toast champagne"),
    ("🎉", "tada party celebrate congrats"),
    ("🎊", "confetti"),
    ("🎁", "gift present"),
    ("🎈", "balloon"),
    ("🎄", "christmas tree xmas"),
    ("🎃", "pumpkin halloween"),
    ("🏆", "trophy win cup"),
    ("🥇", "gold medal first"),
    ("⚽", "soccer football"),
    ("🏀", "basketball"),
    ("🥋", "martial arts uniform karate gi"),
    ("🏋️", "weight lifting gym"),
    ("🎮", "video game controller gaming"),
    ("🎧", "headphones music"),
    ("🎵", "music note"),
    ("🎸", "guitar"),
    ("🎬", "movie clapper film"),
    ("📷", "camera photo"),
    ("💻", "laptop computer"),
    ("🖥️", "desktop computer pc"),
    ("📱", "phone mobile"),
    ("⌨️", "keyboard"),
    ("🖱️", "mouse computer"),
    ("🔋", "battery"),
    ("🔌", "plug electric"),
    ("💡", "bulb idea light"),
    ("🔧", "wrench tool fix"),
    ("🔨", "hammer"),
    ("⚙️", "gear settings"),
    ("🔒", "lock locked"),
    ("🔑", "key"),
    ("📌", "pin pushpin"),
    ("📎", "paperclip"),
    ("✏️", "pencil write"),
    ("📝", "memo note"),
    ("📚", "books study"),
    ("📅", "calendar date"),
    ("⏰", "alarm clock"),
    ("⌛", "hourglass time"),
    ("💰", "money bag"),
    ("💸", "money flying spend"),
    ("📈", "chart up increase"),
    ("📉", "chart down decrease"),
    ("🚀", "rocket launch ship"),
    ("✈️", "airplane plane travel"),
    ("🚗", "car"),
    ("🏠", "house home"),
    ("🌍", "earth globe world"),
    ("✅", "check done yes tick"),
    ("☑️", "ballot check"),
    ("❌", "cross no wrong x"),
    ("⚠️", "warning caution"),
    ("❓", "question"),
    ("❗", "exclamation"),
    ("➡️", "arrow right"),
    ("⬅️", "arrow left"),
    ("⬆️", "arrow up"),
    ("⬇️", "arrow down"),
    ("🔁", "repeat loop"),
    ("🆗", "ok button"),
    ("🆕", "new"),
    ("🇧🇬", "bulgaria flag bg"),
    ("🇬🇧", "uk flag britain"),
    ("🇺🇸", "usa flag america"),
    ("🇩🇪", "germany flag de"),
    ("🇪🇺", "eu flag europe"),
];

/// Matching emoji for a query, best first: (emoji, name).
pub fn search(q: &str, max: usize) -> Vec<(&'static str, &'static str)> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return EMOJI.iter().take(max).map(|(e, k)| (*e, k.split(' ').next().unwrap_or(""))).collect();
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut hits: Vec<(u32, usize)> = Vec::new();
    for (i, (_, kw)) in EMOJI.iter().enumerate() {
        let ks: Vec<&str> = kw.split(' ').collect();
        let mut score = 0u32;
        let mut all = true;
        for w in &words {
            if ks[0] == *w {
                score += 4;
            } else if ks.iter().any(|k| k == w) {
                score += 3;
            } else if ks.iter().any(|k| k.starts_with(w)) {
                score += 1;
            } else {
                all = false;
                break;
            }
        }
        if all {
            hits.push((score, i));
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().take(max).map(|(_, i)| (EMOJI[i].0, EMOJI[i].1.split(' ').next().unwrap_or(""))).collect()
}

/// "emoji fire", "emojis fire", ":fire", "емоджи" -> the search words
pub fn query(text: &str) -> Option<&str> {
    let t = text.trim();
    for p in ["emoji ", "emojis ", "емоджи ", "емотикон "] {
        if t.len() >= p.len() && t[..p.len()].eq_ignore_ascii_case(p) {
            return Some(t[p.len()..].trim());
        }
    }
    if ["emoji", "emojis", "емоджи"].iter().any(|w| t.eq_ignore_ascii_case(w)) {
        return Some("");
    }
    t.strip_prefix(':').filter(|r| r.chars().count() >= 2 && r.chars().all(|c| c.is_alphanumeric() || c == ' '))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds() {
        assert_eq!(search("fire", 3)[0].0, "🔥");
        assert_eq!(search("thumbs up", 3)[0].0, "👍");
        assert_eq!(search("heart", 1)[0].0, "❤️");
        assert!(search("karate", 3).iter().any(|e| e.0 == "🥋"));
        assert_eq!(query("emoji fire"), Some("fire"));
        assert_eq!(query(":fire"), Some("fire"));
        assert_eq!(query("fire"), None);
        assert_eq!(query(":)"), None);
    }
}
