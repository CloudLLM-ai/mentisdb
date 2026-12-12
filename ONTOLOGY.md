# Explicit claims in MentisDB

The Rust library can now distinguish a text match from an assertion.
A probe might find the word Orion in two memories. Only an explicit claim
can say that a service named Orion depends on a library named backon.

```rust
use mentisdb::search::ontology::{Claim, Entity};
use mentisdb::{MentisDb, audience::Audience};

fn example(chain: &mut MentisDb) -> std::io::Result<()> {
    let service = Entity { kind: "service".into(), key: "orion".into() };
    let claim = Claim {
        subject: service.clone(),
        predicate: "depends_on".into(),
        object: Entity { kind: "crate".into(), key: "backon".into() },
        denied: false,
    };
    chain.append_thought("maintainer", claim.to_input().expect("valid claim"))?;
    for evidence in chain.claims_for(Audience::Public, &service, Some("depends_on")) {
        println!("{} {:?}", evidence.thought_id, evidence.claim);
    }
    Ok(())
}
```

Use the normal signing path on a restricted chain. Each finding carries a
versioned tag and JSON payload. The existing tag index narrows the read to
claim candidates. The prototype parses that subset on every query. For a
large registry, benchmark a rebuildable index by subject and predicate.

Identity is exact and scoped to the chain. Two classes can use the same key.
A missing assertion is unknown. A denial is evidence against a claim.
Conflicting evidence stays visible until a writer explicitly corrects or
invalidates a source thought. Resolve each evidence ID using the same
audience and examine signatures and provenance before acting. A claim names
its object in plaintext, so the entire assertion must be safe for its segment.

For a two-hop lookup use the object of each accepted positive claim as the
next subject. Preserve both evidence IDs and enforce a visited set and depth
budget. No automatic inference, schema migration or new network endpoint is
enabled. The next step is to define permitted predicates, domain and range
per chain before adding inference. Never treat lexical similarity as equality.
