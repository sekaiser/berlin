---
id: listing-anchors
kind: note
title: How listing links survive edits
slug: listing-anchors
published: 2026-12-27
description: How Berlin assigns a stable address to a code listing.
---

Add a paragraph above a code listing and its line number in the article
changes. A link to that listing should still work.

[The anchor function](git:berlin@52425a3693b6147bf8f9a10b46e378e136b9f429:crates/bln-document-html/code.rs#L308-L326)
first looks for a name supplied by the author. For an unnamed listing it
derives an identifier from the language and the code. Moving the listing
leaves both inputs unchanged.

[CodeListings::anchor in Berlin’s HTML renderer](git-embed:berlin@52425a3693b6147bf8f9a10b46e378e136b9f429:crates/bln-document-html/code.rs#L308-L326)

Two identical listings in one article would otherwise share an address.
The occurrence counter gives the second copy the suffix `-2`. To keep a link
stable across changes to the code itself, give the listing a name.
