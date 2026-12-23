//! Comprehensive behavioral tests for `mentisdb::search::lemmas`
//! (`expand_lemma` and `lemmatize`).

use mentisdb::search::lemmas::{expand_lemma, lemmatize};
use mentisdb::search::thesaurus::lookup_lemmatized;
#[cfg(feature = "server")]
use mentisdb::server::{start_rest_server, MentisDbServiceConfig};

/// Every irregular verb form in `expand_lemma` maps to its documented base lemma.
#[test]
fn expand_lemma_covers_all_irregular_forms() {
    const CASES: &[(&str, &str)] = &[
        // A
        ("arisen", "arise"),
        ("arose", "arise"),
        ("awoken", "awake"),
        ("awoke", "awake"),
        // B
        ("been", "be"),
        ("was", "be"),
        ("were", "be"),
        ("am", "be"),
        ("is", "be"),
        ("are", "be"),
        ("beaten", "beat"),
        ("became", "become"),
        ("befell", "befall"),
        ("befallen", "befall"),
        ("began", "begin"),
        ("begun", "begin"),
        ("beheld", "behold"),
        ("bent", "bend"),
        ("bereft", "bereave"),
        ("besought", "beseech"),
        ("bet", "bet"),
        ("bade", "bid"),
        ("bidden", "bid"),
        ("bound", "bind"),
        ("bit", "bite"),
        ("bitten", "bite"),
        ("bled", "bleed"),
        ("blew", "blow"),
        ("blown", "blow"),
        ("broke", "break"),
        ("broken", "break"),
        ("bred", "breed"),
        ("brought", "bring"),
        ("broadcast", "broadcast"),
        ("browbeaten", "browbeat"),
        ("built", "build"),
        ("burnt", "burn"),
        ("burned", "burn"),
        ("burst", "burst"),
        ("bought", "buy"),
        // C
        ("cast", "cast"),
        ("caught", "catch"),
        ("chose", "choose"),
        ("chosen", "choose"),
        ("clad", "clothe"),
        ("clung", "cling"),
        ("came", "come"),
        ("cost", "cost"),
        ("crept", "creep"),
        ("cut", "cut"),
        // D
        ("dealt", "deal"),
        ("dug", "dig"),
        ("dived", "dive"),
        ("dove", "dive"),
        ("did", "do"),
        ("done", "do"),
        ("drew", "draw"),
        ("drawn", "draw"),
        ("dreamt", "dream"),
        ("dreamed", "dream"),
        ("drank", "drink"),
        ("drunk", "drink"),
        ("drove", "drive"),
        ("driven", "drive"),
        ("dwelt", "dwell"),
        // E / F
        ("ate", "eat"),
        ("eaten", "eat"),
        ("fell", "fall"),
        ("fallen", "fall"),
        ("fed", "feed"),
        ("felt", "feel"),
        ("fought", "fight"),
        ("found", "find"),
        ("fled", "flee"),
        ("flung", "fling"),
        ("flew", "fly"),
        ("flown", "fly"),
        ("forbade", "forbid"),
        ("forbidden", "forbid"),
        ("forecast", "forecast"),
        ("foresaw", "foresee"),
        ("foreseen", "foresee"),
        ("forgot", "forget"),
        ("forgotten", "forget"),
        ("forgave", "forgive"),
        ("forgiven", "forgive"),
        ("forsook", "forsake"),
        ("forsaken", "forsake"),
        ("froze", "freeze"),
        ("frozen", "freeze"),
        // G
        ("got", "get"),
        ("gotten", "get"),
        ("gave", "give"),
        ("given", "give"),
        ("went", "go"),
        ("gone", "go"),
        ("ground", "grind"),
        ("grew", "grow"),
        ("grown", "grow"),
        // H
        ("had", "have"),
        ("has", "have"),
        ("heard", "hear"),
        ("hid", "hide"),
        ("hidden", "hide"),
        ("hit", "hit"),
        ("held", "hold"),
        ("hurt", "hurt"),
        // K
        ("kept", "keep"),
        ("knelt", "kneel"),
        ("knew", "know"),
        ("known", "know"),
        // L
        ("laid", "lay"),
        ("led", "lead"),
        ("leant", "lean"),
        ("leaned", "lean"),
        ("leapt", "leap"),
        ("leaped", "leap"),
        ("learnt", "learn"),
        ("learned", "learn"),
        ("left", "leave"),
        ("lent", "lend"),
        ("let", "let"),
        ("lay", "lie"),
        ("lain", "lie"),
        ("lit", "light"),
        ("lighted", "light"),
        ("lost", "lose"),
        // M
        ("made", "make"),
        ("meant", "mean"),
        ("met", "meet"),
        ("mislaid", "mislay"),
        ("misled", "mislead"),
        ("misspelt", "misspell"),
        ("misspelled", "misspell"),
        ("mistook", "mistake"),
        ("mistaken", "mistake"),
        ("misunderstood", "misunderstand"),
        ("mowed", "mow"),
        ("mown", "mow"),
        // O
        ("outdid", "outdo"),
        ("outdone", "outdo"),
        ("overcame", "overcome"),
        ("overdone", "overdo"),
        ("overdrew", "overdraw"),
        ("overdrawn", "overdraw"),
        ("overate", "overeat"),
        ("overeaten", "overeat"),
        ("overhung", "overhang"),
        ("overheard", "overhear"),
        ("overlaid", "overlay"),
        ("overpaid", "overpay"),
        ("overrode", "override"),
        ("overridden", "override"),
        ("overran", "overrun"),
        ("overrun", "overrun"),
        ("oversaw", "oversee"),
        ("overseen", "oversee"),
        ("overslept", "oversleep"),
        ("overtook", "overtake"),
        ("overtaken", "overtake"),
        ("overthrew", "overthrow"),
        ("overthrown", "overthrow"),
        ("overwrote", "overwrite"),
        ("overwritten", "overwrite"),
        // P
        ("paid", "pay"),
        ("pled", "plead"),
        ("pleaded", "plead"),
        ("preset", "preset"),
        ("proved", "prove"),
        ("proven", "prove"),
        ("put", "put"),
        // Q
        ("quit", "quit"),
        ("quitted", "quit"),
        // R
        ("read", "read"),
        ("rebuilt", "rebuild"),
        ("recast", "recast"),
        ("redid", "redo"),
        ("redone", "redo"),
        ("remade", "remake"),
        ("rent", "rend"),
        ("repaid", "repay"),
        ("reran", "rerun"),
        ("resold", "resell"),
        ("reset", "reset"),
        ("rethought", "rethink"),
        ("rewound", "rewind"),
        ("rewrote", "rewrite"),
        ("rewritten", "rewrite"),
        ("rid", "rid"),
        ("rode", "ride"),
        ("ridden", "ride"),
        ("rang", "ring"),
        ("rung", "ring"),
        ("rose", "rise"),
        ("risen", "rise"),
        ("ran", "run"),
        // S
        ("saw", "see"),
        ("seen", "see"),
        ("sought", "seek"),
        ("sold", "sell"),
        ("sent", "send"),
        ("set", "set"),
        ("sewed", "sew"),
        ("sewn", "sew"),
        ("shook", "shake"),
        ("shaken", "shake"),
        ("shaved", "shave"),
        ("shaven", "shave"),
        ("sheared", "shear"),
        ("shorn", "shear"),
        ("shed", "shed"),
        ("shone", "shine"),
        ("shined", "shine"),
        ("shat", "shit"),
        ("shod", "shoe"),
        ("shot", "shoot"),
        ("showed", "show"),
        ("shown", "show"),
        ("shrank", "shrink"),
        ("shrunk", "shrink"),
        ("shut", "shut"),
        ("sang", "sing"),
        ("sung", "sing"),
        ("sank", "sink"),
        ("sunk", "sink"),
        ("sat", "sit"),
        ("slew", "slay"),
        ("slain", "slay"),
        ("slept", "sleep"),
        ("slid", "slide"),
        ("slung", "sling"),
        ("slunk", "slink"),
        ("slit", "slit"),
        ("smelt", "smell"),
        ("smelled", "smell"),
        ("smote", "smite"),
        ("sowed", "sow"),
        ("sown", "sow"),
        ("spoke", "speak"),
        ("spoken", "speak"),
        ("sped", "speed"),
        ("speeded", "speed"),
        ("spelt", "spell"),
        ("spelled", "spell"),
        ("spent", "spend"),
        ("spilled", "spill"),
        ("spilt", "spill"),
        ("spun", "spin"),
        ("spat", "spit"),
        ("split", "split"),
        ("spoilt", "spoil"),
        ("spoiled", "spoil"),
        ("spoon-fed", "spoon-feed"),
        ("spread", "spread"),
        ("sprang", "spring"),
        ("sprung", "spring"),
        ("stood", "stand"),
        ("stole", "steal"),
        ("stolen", "steal"),
        ("stuck", "stick"),
        ("stung", "sting"),
        ("stank", "stink"),
        ("stunk", "stink"),
        ("strewed", "strew"),
        ("strewn", "strew"),
        ("strode", "stride"),
        ("stridden", "stride"),
        ("struck", "strike"),
        ("stricken", "strike"),
        ("strung", "string"),
        ("strove", "strive"),
        ("striven", "strive"),
        ("swore", "swear"),
        ("sworn", "swear"),
        ("sweat", "sweat"),
        ("sweated", "sweat"),
        ("swept", "sweep"),
        ("swelled", "swell"),
        ("swollen", "swell"),
        ("swam", "swim"),
        ("swum", "swim"),
        ("swung", "swing"),
        // T
        ("took", "take"),
        ("taken", "take"),
        ("taught", "teach"),
        ("tore", "tear"),
        ("torn", "tear"),
        ("told", "tell"),
        ("thought", "think"),
        ("thrived", "thrive"),
        ("throve", "thrive"),
        ("threw", "throw"),
        ("thrown", "throw"),
        ("thrust", "thrust"),
        ("trod", "tread"),
        ("trodden", "tread"),
        ("typecast", "typecast"),
        // U
        ("understood", "understand"),
        ("undertook", "undertake"),
        ("undertaken", "undertake"),
        ("underwent", "undergo"),
        ("undergone", "undergo"),
        ("undid", "undo"),
        ("undone", "undo"),
        ("upset", "upset"),
        // W
        ("woke", "wake"),
        ("woken", "wake"),
        ("wore", "wear"),
        ("worn", "wear"),
        ("wove", "weave"),
        ("woven", "weave"),
        ("wed", "wed"),
        ("wedded", "wed"),
        ("wept", "weep"),
        ("wet", "wet"),
        ("wetted", "wet"),
        ("won", "win"),
        ("wound", "wind"),
        ("withdrew", "withdraw"),
        ("withdrawn", "withdraw"),
        ("withheld", "withhold"),
        ("withstood", "withstand"),
        ("wrung", "wring"),
        ("wrote", "write"),
        ("written", "write"),
    ];

    for &(form, expected) in CASES {
        assert_eq!(
            expand_lemma(form),
            Some(expected),
            "expand_lemma({form:?}) should return {expected:?}"
        );
    }
}

#[test]
fn expand_lemma_returns_none_for_regular_base_uppercase_and_empty_tokens() {
    for token in [
        "", "go", "write", "walked", "talking", "regular", "WENT", "Went", "123",
    ] {
        assert_eq!(expand_lemma(token), None, "token={token:?}");
    }
}

#[test]
fn lemmatize_preserves_ing_noun_denylist_and_short_ing_words() {
    const DENYLIST: &[&str] = &[
        "thing",
        "string",
        "ring",
        "bring",
        "swing",
        "morning",
        "evening",
        "ceiling",
        "wing",
        "king",
        "sing",
        "cling",
        "fling",
        "sting",
        "sling",
        "spring",
        "offspring",
        "nursing",
        "erring",
        "shilling",
        "farthing",
        "pudding",
        "dumpling",
        "darling",
        "sterling",
        "shelling",
        "booking",
        "meaning",
        "warning",
        "meeting",
        "training",
        "painting",
        "drawing",
    ];

    for &word in DENYLIST {
        assert_eq!(
            lemmatize(word),
            None,
            "denylisted -ing noun {word:?} must not be stripped"
        );
        assert_eq!(
            lemmatize(&word.to_ascii_uppercase()),
            None,
            "uppercase denylisted -ing noun {word:?} must not be stripped"
        );
    }

    // Length <= 4 does not enter the -ing heuristic.
    for short in ["ing", "zing", "ping", "ding"] {
        assert_eq!(lemmatize(short), None, "short -ing token {short:?}");
    }
}

#[test]
fn lemmatize_handles_regular_ing_ed_es_and_s_heuristics() {
    // Irregulars take precedence.
    assert_eq!(lemmatize("went").as_deref(), Some("go"));
    assert_eq!(lemmatize("arisen").as_deref(), Some("arise"));
    assert_eq!(lemmatize("spoon-fed").as_deref(), Some("spoon-feed"));

    // -ing: doubled consonant vs doubled vowel vs plain stem + case folding.
    assert_eq!(lemmatize("running").as_deref(), Some("run"));
    assert_eq!(lemmatize("stopping").as_deref(), Some("stop"));
    assert_eq!(lemmatize("seeing").as_deref(), Some("see"));
    assert_eq!(lemmatize("fleeing").as_deref(), Some("flee"));
    assert_eq!(lemmatize("walking").as_deref(), Some("walk"));
    assert_eq!(lemmatize("JUMPING").as_deref(), Some("jump"));

    // -ed: short guard, doubled consonant, doubled vowel, -ied, plain stem.
    assert_eq!(lemmatize("ed"), None);
    assert_eq!(lemmatize("red"), None);
    assert_eq!(lemmatize("bed"), None);
    assert_eq!(lemmatize("stopped").as_deref(), Some("stop"));
    assert_eq!(lemmatize("planned").as_deref(), Some("plan"));
    assert_eq!(lemmatize("booed").as_deref(), Some("boo"));
    assert_eq!(lemmatize("helped").as_deref(), Some("help"));
    assert_eq!(lemmatize("carried").as_deref(), Some("carry"));
    assert_eq!(lemmatize("studied").as_deref(), Some("study"));
    assert_eq!(lemmatize("WALKED").as_deref(), Some("walk"));

    // -es: matching sibilant/o stems strip -es; other -es fall through to -s.
    assert_eq!(lemmatize("catches").as_deref(), Some("catch"));
    assert_eq!(lemmatize("pushes").as_deref(), Some("push"));
    assert_eq!(lemmatize("fixes").as_deref(), Some("fix"));
    assert_eq!(lemmatize("buzzes").as_deref(), Some("buzz"));
    assert_eq!(lemmatize("goes").as_deref(), Some("go"));
    assert_eq!(lemmatize("makes").as_deref(), Some("make"));
    assert_eq!(lemmatize("takes").as_deref(), Some("take"));

    // -s: short guard, -ss guard, regular -s.
    assert_eq!(lemmatize("s"), None);
    assert_eq!(lemmatize("as"), None);
    assert_eq!(lemmatize("us"), None);
    assert_eq!(lemmatize("boss"), None);
    assert_eq!(lemmatize("glass"), None);
    assert_eq!(lemmatize("class"), None);
    assert_eq!(lemmatize("runs").as_deref(), Some("run"));
    assert_eq!(lemmatize("WALKS").as_deref(), Some("walk"));

    // Non-matching tokens return None.
    for token in ["", "a", "cat", "rust", "memory", "12345"] {
        assert_eq!(lemmatize(token), None, "token={token:?}");
    }
}

/// The silent-e rules give back the whole stem: they once dropped its last
/// consonant.
#[test]
fn silent_e_rules_keep_the_consonant() {
    assert_eq!(lemmatize("hoped").as_deref(), Some("hope"));
    assert_eq!(lemmatize("coped").as_deref(), Some("cope"));
    assert_eq!(lemmatize("seeking").as_deref(), Some("seek"));
    assert_eq!(lemmatize("peeking").as_deref(), Some("peek"));
}

/// Words whose suffix rules once indexed by bytes where they meant characters:
/// each of these panicked.
const NON_ASCII_INFLECTIONS: [&str; 6] =
    ["caféing", "ééing", "éed", "ééed", "naïveed", "日本語語ing"];

#[test]
fn non_ascii_words_are_stemmed_without_panicking() {
    for word in NON_ASCII_INFLECTIONS {
        let _ = lemmatize(word);
        let _ = lookup_lemmatized(word);
    }
    assert_eq!(lemmatize("caféing").as_deref(), Some("café"));
    // A doubled non-vowel is undoubled whole, however many bytes it takes.
    assert_eq!(lemmatize("ééing").as_deref(), Some("é"));
    assert_eq!(lemmatize("éed").as_deref(), Some("é"));
}

/// Query text reaches the suffix rules through thesaurus expansion, so a search
/// is all it takes to run them.
#[cfg(feature = "server")]
#[tokio::test]
async fn a_ranked_search_with_non_ascii_words_is_answered() {
    let dir = tempfile::tempdir().unwrap();
    let config = MentisDbServiceConfig::new(
        dir.path().into(),
        "lemmas",
        mentisdb::StorageAdapterKind::Binary,
    );
    let server = start_rest_server(std::net::SocketAddr::from(([127, 0, 0, 1], 0)), config)
        .await
        .unwrap();
    let base = format!("http://{}", server.local_addr());
    let client = reqwest::Client::new();
    let post = |path: &str, body: serde_json::Value| {
        let request = client
            .post(format!("{base}{path}"))
            .header("content-type", "application/json")
            .body(body.to_string());
        async move {
            let response = request.send().await.expect("the server hung up");
            let status = response.status().as_u16();
            (status, response.text().await.unwrap())
        }
    };
    let thought = serde_json::json!({
        "agent_id": "a1", "thought_type": "Summary", "content": "notes on the café rota",
    });
    let (status, reply) = post("/v1/thoughts", thought).await;
    assert_eq!(status, 200, "{reply}");
    for word in NON_ASCII_INFLECTIONS {
        let query = serde_json::json!({"text": format!("café {word}")});
        let (status, reply) = post("/v1/ranked-search", query).await;
        assert_eq!(status, 200, "{word}: {reply}");
        assert!(reply.contains("notes on the café rota"), "{word}: {reply}");
    }
}
