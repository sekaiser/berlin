// The source directory is a separate, local copy of Berlin's public main.
let content = catalog([
    load_git("source.git", #{
        id: "berlin", revision: "52425a3693b6147bf8f9a10b46e378e136b9f429",
        history: 8, authors: true, messages: true, archive: true, tags: true,
        clone_url: "https://github.com/sekaiser/berlin.git",
        pins: [#{commit: "52425a3693b6147bf8f9a10b46e378e136b9f429",
                 path: "crates/bln-document-html/code.rs"}]
    }),
    documents(load_markdown("content/*.md")),
    resources(load_data("notebook.yaml"))
]);

pipeline site {
    output render_html(compose(content, repository_site("berlin")), "_site", html_config(#{
        theme: "@notebook", url: "https://sekaiser.github.io/berlin/",
        title: "Berlin", author: "Sebastian Kaiser",
        description: "Berlin source, documentation and history."
    })).deploy_to(github_pages("sekaiser/berlin"));
}
