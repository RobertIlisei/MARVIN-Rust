//! Whether a text reads as English. The words that make an act the user's are
//! English ones ([`crate::ordinary::kept_word`]): a text they cannot be looked
//! for in is not read, so it is the user's as well.
//!
//! The limit: a few words of another language inside an English sentence pass,
//! and so do words with `_`, `.`, `:` or a digit, because names of a project
//! look the same. "Please sterge baza de date now" passes. The gate still reads
//! every act that follows, by the act and not by its words.

use std::collections::HashSet;
use std::sync::LazyLock;

/// Common words that a text in another language does not have by chance.
const ENGLISH: &str = "
the and that this these those there their them they then than with without within which while when
where what who whose why how has have having had been being were are will would should could can
cannot must might may shall does did done doing not nothing none never only also already always
again against after before because between both but each every either neither else ever few many
more most much other another others our ours own over under until upon very you your yours we it its
itself from into onto out off for if or by be to of one two three four five first second third last
next new old same such some any all here now just like still too yet about above below across along
around away back behind beside down up during through toward towards per via
add adds added adding allow allows allowed answer answers approve ask asks asked avoid become begin
break breaks broken bring build builds building built call calls called carry change changes changed
changing check checks checked checking choose clean clear close closes closed come comes copy count
counts cover covers create creates created creating cut deal decide drop each end ends ended enough
expect expected explain fail fails failed failing failure fall fetch fill find finds finish finished
fit fix fixes fixed fixing follow follows followed found gets get getting give gives given go goes
going gone got grow happen happens help helps hide hold holds keep keeps kept know known knows lead
learn leave leaves left let lets list lists listed load loads look looks lose lost made make makes
making match matches mean means meet merge merged miss missing mixed move moves moved moving need
needs needed open opens opened pass passes passed passing pick picks place plan plans planned point
prefer print pull push put puts raise raised read reads reading ready refuse refused remove removes
removed rename renamed render replace replaced report reports return returns returned reuse review
round rounded rounding rounds run runs running save saved saves say says see seen send sends sent
set sets show shows shown sort sorted split start starts started starting stay stays step steps stop
stops stopped store stored stores suggest support switch take takes taken tell tells think throw
throws together told track tried tries try trying turn turns understand update updates updated use
used user users uses using wait waits walk want wants wanted warn watch went work works worked
working write writes writing written wrote wrong
able address amount answer area bad behaviour behavior best better big black blue board body book
bottom box branch brief button case cases change choice code colour color column columns command
commands common complete correct cost current customer customers database date day days deep
default different difference easy edge empty english entry error errors even exact example examples
extra false far fast feature features field fields file files final folder folders free full
function good great green group half hand handle hard head header heading height help high hour hours
idea input instead issue issues item items job jobs kind know label large later layer less letter
letters level library light line lines link little local long longer low main meaning message
messages method might milliseconds minute minutes month name named names near note notes number
numbers often once open option options order orders output owner page pages parent part parts
password path people piece please possible problem project query question questions quick quite
rather real really reason record records red related request requests response rest result results
right row rows rule rules safe screen search section select sentence separate share shared short side
sign simple simply since single size slow small something soon sound space stack state stated
statement story string strings strong style subject sure table tables tag task tasks test tested
testing tests text thing things though time times title today together top total totals tree true
twice type types unit unless usual usually valid value values view warning way ways week weeks well
accept accepted according achieve across actually affected afraid ago agree ahead alike alive allowed almost alone
alongside alternative although altogether among anybody anyone anything anyway anywhere apart appear appears argue
arrive arrow aside asleep aware awake awkward badge bare barely became beforehand began begun behave being believe
belong belongs beneath beyond bind blank blind blur boot borrow bound breadth brief broad broke brought browse
bucket buffer bug bulk bullet bump bundle burst busy button buttons bypass careful catch caught cause causes cheap
child children choose chose chosen chunk cleanup cleared clearly clever clicked clock closer clue clumsy cold
collapse comment comments compare compute concern confirm consider contain contains content contents count
crash crashed cross crowd currently cursor damage dark dead deleted deliver delete depend depends depth
describe describes design despite detail details develop devices dialog differ dirty disabled discard dismiss display
distinct doing done dots double doubt downstream dozen draft drag draw drawn drew drift drive drop dropped dry due
dull duplicate earlier early easier easily effort eight empty enable enabled engine enough ensure entirely entries
equal escape even evening event events everybody everyone everything everywhere exactly except exist existing exists
expand expensive experience explicit export extend extract faced fact failure fair faster feed feel fell felt fewer
fifth fifty finally findings fine fire flag flags flat floor folded font footer forbid forever forget forgot former
forward fourth fresh friday friend front fully funny further gain gap gather gave gentle girl glance goal goals goodbye
grab grey grid grew ground grow growth guard guess guide handles handled happened happy harder hardly harm health
healthy heavy held hence hidden hint hits hole holes home honest hope hot hover however huge hundred hurry hurt icon icons
ignore ignored image images immediately improve inside instead intended involved inner isolated itself join jump
kept keyboard kill kit knew knob knowledge labels landed landing latest laugh lay layout leading least legacy length
lie lift lightly likely likewise limit limits listen live lives lock locked logged longest loop loose lots loud lower
mainly mandatory manual marked marker marks math maybe meant meanwhile measure measured members memory
mention menu middle midnight mind minor mirror mistake modern monday morning mostly motion mouse nearby nearly neat
neutral nested nevertheless nice night nine nobody noise none nor normal notice noticed nowhere null nudge obvious
odd older ones onto optional otherwise ought outcome outdated outside overall overview owned owns pace package
padding paid pair panel paragraph parse passage past patch paths pattern pause paused peak pending perhaps
permission pieces pipe pitch placed plain planning play plus polish pool poor popup pretty prevent previous price
prior process processes produce produced progress promise prompt proof proper properly proposal propose protect prove
provide provides pure purpose quarter quiet quote quoted quotes random range rare rather raw reach reached reader reads
reason rebuild receive received recent recently redirect reduce refactor reference refresh regular reject rejected
related relevant reload remain remains remember remind repeat repeated reply repository require required requires
reset resize resolve resolved resume reveal revert reverse reviewer rewrite ring risk risky role roles roll room root rough
roughly route routes sad said sake same sample saw scale schedule scope score scroll seconds secret seemed seems seldom
self sense seven several severe shadow shape shapes sharp shell shelf shift ship shipped shorter shot shortly should
shrink sides sidebar silent similar six skill skills skip sleep slightly slot slow smaller smooth snapshot software solid
solve somebody someone sometimes somewhat somewhere source sources spaces speak specific speed spend spent spot
spread stable stale standard steady stick stuck strange stream stretch strict strip stroke struck structure stuff
subset succeed success suddenly suggested suite summary surface surprise survive swap sweep swift tail talk tap
target targets teach team tenth terms thank thanks themselves therefore thin third thirty thorough thought thousand
thread threads threshold throughout thus tick tidy tighten till tiny tip tips toggle tomorrow tonight tool tools
topic touch touched touches tough toward trace track trail transcript travel treat trial trick trigger trim trouble
trust truth tune tuple twelve twenty typed unable unclear underlying undo unhappy unique unknown unlike unlikely
unread unsaved unused upper upstream useful usage useless utility verify visible visit voice wake warm warnings watched
weak wear weekend weight weird welcome wherever whichever whoever whose widely wider widget wind wired wise
wish wonder wondering wood worry worse worst worth wrap wrapped wrapper yellow yesterday yet yourself zero ten eleven
checkout worktree branches merges pushed pushes built builds stay teal navy cart invoice invoices parser retry retries
fallback tests unit units helper helpers lint footer sidebar tooltip dashboard payload endpoint endpoints handler
whether white whole wide width window word words world year years yes
";

/// Words other languages have as well, and those that software uses in all of
/// them. They say nothing either way.
const NEITHER: &str = "
of or to be by for am an as at do go he if in is it me my no on so us we all are but can care come
den der des die dies hat her hier his man mode more most name note once para plan point pour rest
sale son table tag test tests text time total type van war was water will wit fire mind six ten pure
final base central general normal global local fast lag brand bank park alert parallel exact extra
super sinus minus plus minute format front service image page simple double possible rare large
api app backend build cache client code cluster commit css data database debug demo email error file
files frontend git html http index info input item javascript json layout link linux list log login
mac main merge model module monitor offline online output page parser password path pdf plugin
postgres port project prompt python query queue react redis rest router rust script server session
software sql sqlite status string style system tab template timeout token typescript update url
version web widget window windows worker xml yaml
";

struct Lists {
    english: HashSet<&'static str>,
    neither: HashSet<&'static str>,
}

static LISTS: LazyLock<Lists> = LazyLock::new(|| {
    let neither: HashSet<&str> = NEITHER.split_whitespace().collect();
    let english = ENGLISH
        .split_whitespace()
        .filter(|w| !neither.contains(w))
        .collect();
    Lists { english, neither }
});

/// Few enough to be a name, or a list of names.
const FEW: usize = 4;
/// As many unknown words in a row are another language, wherever they stand.
const RUN: usize = 6;
/// Endings that words of Latin origin have in many languages.
const SHARED_ENDINGS: [&str; 22] = [
    "tion", "tions", "sion", "ment", "ments", "ance", "ence", "ant", "ent", "al", "ic", "ive",
    "ble", "or", "um", "us", "ity", "ist", "ism", "ical", "ous", "ure",
];
const ENGLISH_ENDINGS: [&str; 7] = ["ness", "ful", "less", "ought", "ight", "ship", "ings"];

/// A listed word, or one made from it.
fn made_of(word: &str) -> bool {
    let known = |w: &str| LISTS.english.contains(w);
    let base = |b: &str| {
        let doubled = || {
            let mut cs = b.chars().rev();
            cs.next() == cs.next() && known(&b[..b.len() - 1])
        };
        b.len() > 2
            && (known(b)
                || b.len() > 3 && LISTS.neither.contains(b)
                || known(&format!("{b}e"))
                || known(&format!("{b}y"))
                || doubled())
    };
    known(word)
        || [
            "s", "es", "ed", "d", "ing", "er", "ers", "r", "ly", "n", "ied", "ies", "est", "able",
        ]
        .iter()
        .any(|end| word.strip_suffix(end).is_some_and(base))
}

/// Whether a word is an English one. Nothing: it may be either.
fn known(word: &str) -> Option<bool> {
    let ends = |all: &[&str]| all.iter().any(|end| word.ends_with(end));
    if LISTS.neither.contains(word) {
        None
    } else if made_of(word) || word.len() > 4 && ends(&ENGLISH_ENDINGS) {
        Some(true)
    } else if word.len() > 5 && ends(&SHARED_ENDINGS) {
        None
    } else {
        Some(false)
    }
}

/// The words of a sentence that say something, `true` for an English one.
/// Names in code, abbreviations and numbers say nothing.
fn words(sentence: &str) -> Vec<bool> {
    let shouted = !sentence.chars().any(|c| c.is_ascii_lowercase());
    let code = |w: &str| {
        let b = w.as_bytes();
        w.contains(['.', '_', '(', ':', '=', '<', '@', '#'])
            || b.iter().any(u8::is_ascii_digit)
            || b.windows(2)
                .any(|p| p[1].is_ascii_uppercase() && (!shouted || p[0].is_ascii_lowercase()))
    };
    sentence
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
        .filter(|w| !code(w))
        .filter_map(|word| {
            // `don't`, `tab's`, `half-open`: by their parts.
            let word = word.to_ascii_lowercase();
            let parts: Vec<bool> = word
                .split(|c: char| !c.is_ascii_alphabetic())
                .filter(|p| p.len() > 1)
                .filter_map(known)
                .collect();
            (!parts.is_empty()).then(|| parts.contains(&true))
        })
        .collect()
}

/// The first piece that does not read as English, shortened, or nothing.
///
/// Sentence by sentence, so that one in another language does not hide among
/// English ones. Pieces of a few words are read together with what follows.
pub(crate) fn not_english(texts: &[&str]) -> Option<String> {
    let shown = |piece: &str| Some(piece.trim().chars().take(60).collect::<String>());
    let foreign = |all: &[bool]| all.iter().filter(|w| **w).count() * 3 < all.len();
    let sentences = texts.iter().flat_map(|t| {
        t.split_inclusive(|c: char| c.is_whitespace())
            .fold(vec![String::new()], |mut all, word| {
                let end =
                    word.ends_with('\n') || word.trim_end().ends_with(['.', '!', '?', ';', ':']);
                if let Some(last) = all.last_mut() {
                    last.push_str(word);
                }
                if end {
                    all.push(String::new());
                }
                all
            })
    });
    let mut held: Vec<bool> = Vec::new();
    let mut first = String::new();
    let mut run = 0;
    let mut enough = false;
    for sentence in sentences {
        let all = words(&sentence);
        if all.len() > 1 && !all.contains(&true) {
            return shown(&sentence);
        }
        for known in &all {
            run = if *known { 0 } else { run + 1 };
            if run >= RUN {
                return shown(&sentence);
            }
        }
        if held.is_empty() {
            first = sentence;
        }
        held.extend(all);
        if held.len() >= FEW {
            if foreign(&held) {
                return shown(&first);
            }
            held.clear();
            enough = true;
        }
    }
    // The words left at the end. When they are all there is, one of a name is
    // still too few to tell.
    let bad = if enough {
        held.len() > 1 && !held.contains(&true)
    } else {
        foreign(&held)
    };
    if bad { shown(&first) } else { None }
}
