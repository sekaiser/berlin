;;; tests.el --- Isolated export contract tests -*- lexical-binding: t; -*-

(require 'ert)
(load (expand-file-name "export.el" (file-name-directory load-file-name)))
(load (expand-file-name "code-results-tests.el" (file-name-directory load-file-name)))
(load (expand-file-name "knowledge-tests.el" (file-name-directory load-file-name)))

(defconst berlin-math-fixture
  (expand-file-name "../fixtures/mathematics/article.org" (file-name-directory load-file-name)))

(ert-deftest berlin-export-consumes-captured-org-without-rewriting-the-source ()
  (let* ((directory (make-temp-file "berlin-org-snapshot-" t))
         (source (expand-file-name "source.org" directory))
         (snapshot (expand-file-name "inputs.json" directory))
         (origins (expand-file-name "origins.json" directory))
         (original ":PROPERTIES:\n:ID: captured-note\n:END:\n#+TITLE: Captured note\n\nCaptured body.\n")
         (changed ":PROPERTIES:\n:ID: changed-note\n:END:\n#+TITLE: Changed note\n\nLater body.\n")
         (process-environment (copy-sequence process-environment)))
    (unwind-protect
        (progn
          (with-temp-file source (insert original))
          (let ((hash (berlin-file-sha256 source)))
            (with-temp-file snapshot
              (insert (json-encode `((,(file-truename source) . ((text . ,original) (sha256 . ,hash)))))))
            (with-temp-file source (insert changed))
            (setenv "BERLIN_ORG_INPUT_SNAPSHOT" snapshot)
            (setenv "BERLIN_ORG_SOURCE_MAP" origins)
            (let ((command-line-args-left (list directory "notes" source)))
              (berlin-ox-hugo-command nil))
            (with-temp-buffer
              (insert-file-contents (expand-file-name "content/notes/source.md" directory))
              (should (search-forward "Captured body." nil t))
              (should-not (search-forward "Later body." nil t)))
            (should (equal (with-temp-buffer (insert-file-contents source) (buffer-string)) changed))
            (let* ((json-object-type 'alist)
                   (document (elt (alist-get 'documents (json-read-file origins)) 0)))
              (should (equal (alist-get 'source_hash document) hash)))))
      (when-let* ((buffer (get-file-buffer source)))
        (with-current-buffer buffer (set-buffer-modified-p nil)) (kill-buffer buffer))
      (delete-directory directory t))))

(ert-deftest berlin-native-citations-and-equation-references ()
  (let* ((directory (make-temp-file "berlin-citations-" t))
         (source (expand-file-name "source.org" directory)))
    (unwind-protect
        (progn
          (with-temp-file (expand-file-name "sources.bib" directory)
            (insert "@misc{example, author={Example Author}, title={Synthetic Citation}, year={2026}}"))
          (with-temp-file source
            (insert ":PROPERTIES:\n:ID: cite-note\n:END:\n#+TITLE: Reference Note\n#+bibliography: sources.bib\n\n"
                    "See [cite:@example p. 7] and equation \\eqref{eq:sum}.\n\n"
                    "\\begin{equation}\nx=a+b \\label{eq:sum}\n\\end{equation}\n\n#+print_bibliography:\n"))
          (let ((command-line-args-left (list directory "notes" source))) (berlin-ox-hugo-command nil))
          (with-temp-buffer
            (insert-file-contents (expand-file-name "content/notes/source.md" directory))
            (let ((markdown (buffer-string)))
              (dolist (text '("references:" "Synthetic Citation" "\\cite{example}" "p. 7" "\\eqref{eq:sum}" "\\label{eq:sum}"))
                (should (string-match-p (regexp-quote text) markdown)))))
          (when-let* ((binary (getenv "BERLIN_TEST_BINARY")))
            (with-temp-file (expand-file-name "berlin.pipeline.rhai" directory)
              (insert "pipeline org { output export_org(load_org(\"*.org\"), \"ox-hugo\", \".berlin/generated/org\", \"notes\"); }\n"
                      "fn draft(c) { let entries=[]; for r in c.select(#{origins_any:[\"local\"]}) { entries.push(view_component(\"berlin.excerpt@1\",#{source:document_excerpt(c,r.id)},#{})); } publication(\"draft\",#{title:\"Exported document\"},entries) } pipeline test { output render_text(compose(catalog([documents(load_markdown(\".berlin/generated/org/content/notes/*.md\"))],publication_options(#{source_site_url:\"https://example.test\"})),Fn(\"draft\")),\"drafts\",text_config(#{})); }"))
            (let ((default-directory directory) (process-environment (copy-sequence process-environment)))
              (setenv "BERLIN_DIR" directory)
              (dolist (pipeline '("org" "test"))
                (with-temp-buffer
                  (let ((status (call-process binary nil t nil "build" "--pipeline" pipeline)))
                    (should (equal (list status (unless (equal status 0) (buffer-string))) '(0 nil)))))))))
      (when-let* ((buffer (get-file-buffer source))) (kill-buffer buffer))
      (delete-directory directory t))))

(ert-deftest berlin-math-does-not-enable-a-tex-toolchain ()
  (should (berlin-latex-enabled-p '(:with-latex t)))
  (should (berlin-latex-enabled-p '(:with-latex mathjax)))
  (should-not (berlin-latex-enabled-p '(:with-latex nil)))
  (dolist (mode '(dvipng dvisvgm imagemagick verbatim))
    (should-error (berlin-latex-enabled-p (list :with-latex mode)))))

(ert-deftest berlin-export-preserves-math-without-markdown-escaping-or-babel ()
  (let* ((directory (make-temp-file "berlin-math-export-" t))
         (source (expand-file-name "source.org" directory))
         (fragment-translator (symbol-function 'org-blackfriday-latex-fragment))
         (environment-translator (symbol-function 'org-blackfriday-latex-environment)))
    (unwind-protect
        (progn
          (copy-file berlin-math-fixture source)
          (let ((command-line-args-left (list directory "notes" source)))
            (berlin-ox-hugo-command nil))
          (should (eq fragment-translator (symbol-function 'org-blackfriday-latex-fragment)))
          (should (eq environment-translator (symbol-function 'org-blackfriday-latex-environment)))
          (with-temp-buffer
            (insert-file-contents (expand-file-name "content/notes/source.md" directory))
            (let ((markdown (buffer-string)))
              (dolist (tex '("\\(x_i\\)" "\\frac{1}{2}" "\\sum_{i=1}^{n}" "```math\n\\begin{align*}"))
                (should (string-match-p (regexp-quote tex) markdown)))
              (should-not (string-match-p (regexp-quote "x\\_i") markdown))
              (should-not (string-match-p (regexp-quote "\\\\[\n") markdown))))
          ;; Feed the real export through Berlin's parser, without a theme or TeX engine.
          (when-let* ((binary (getenv "BERLIN_TEST_BINARY")))
            (with-temp-file (expand-file-name "berlin.pipeline.rhai" directory)
              (insert "fn draft(c) { let entries=[]; for r in c.select(#{origins_any:[\"local\"]}) { entries.push(view_component(\"berlin.excerpt@1\",#{source:document_excerpt(c,r.id)},#{})); } publication(\"draft\",#{title:\"Exported document\"},entries) } pipeline test { output render_text(compose(catalog([documents(load_markdown(\"content/notes/*.md\"))],publication_options(#{source_site_url:\"https://example.test\"})),Fn(\"draft\")),\"drafts\",text_config(#{})); }"))
            (let ((default-directory directory)
                  (process-environment (copy-sequence process-environment)))
              (setenv "BERLIN_DIR" directory)
              (with-temp-buffer
                (let ((status (call-process binary nil t nil "build" "--pipeline" "test")))
                  (should (equal (list status (and (not (equal status 0)) (buffer-string))) '(0 nil))))))))
      (when-let* ((buffer (get-file-buffer source))) (kill-buffer buffer))
      (delete-directory directory t))))

(ert-deftest berlin-export-preserves-document-and-heading-identity ()
  (let* ((directory (make-temp-file "berlin-reference-export-" t))
         (source (expand-file-name "source.org" directory))
         (target (expand-file-name "target.org" directory))
         (origins (expand-file-name "origins.json" directory))
         (process-environment (copy-sequence process-environment))
         (translator (symbol-function 'org-hugo-heading))
         (org-id-locations nil))
    (unwind-protect
        (progn
          (setenv "BERLIN_ORG_SOURCE_MAP" origins)
          (with-temp-file source
            (insert ":PROPERTIES:\n:ID: source-id\n:END:\n#+TITLE: Source\n#+HUGO_SLUG: stable-source\n#+HUGO_CUSTOM_FRONT_MATTER: :comments true :previous_slugs '(\"old-source\")\n\n"
                    "Builds on [[id:target-id][Target]] and [[id:heading-id][Details]].\n\n"
                    "An unresolved [[id:unpublished-id][reference]] stays inspectable.\n\n"
                    "A [[/tags/example.html][site link]] stays a URL.\n\n"
                    "#+begin_src emacs-lisp :exports results\n(error \"Babel must not execute during export\")\n#+end_src\n"))
          (with-temp-file target
            (insert ":PROPERTIES:\n:ID: target-id\n:END:\n#+TITLE: Target\n\n* Details\n:PROPERTIES:\n:ID: heading-id\n:CUSTOM_ID: details\n:END:\nBody.\n"))
          (let ((command-line-args-left (list directory "notes" source target)))
            (berlin-ox-hugo-command nil))
          (should (eq translator (symbol-function 'org-hugo-heading)))
          (let* ((data (with-temp-buffer
                         (insert-file-contents origins)
                         (json-parse-buffer :object-type 'alist :array-type 'list :null-object nil)))
                 (export (cadr (alist-get 'documents data)))
                 (heading (car (alist-get 'headings export))))
            (should (= 1 (alist-get 'schema_version data)))
            (should (equal "target-id" (alist-get 'document export)))
            (should (file-equal-p target (alist-get 'source export)))
            (should (equal (berlin-file-sha256 target) (alist-get 'source_hash export)))
            (should (equal (berlin-file-sha256 (alist-get 'markdown export))
                           (alist-get 'markdown_hash export)))
            (should (equal "details" (alist-get 'fragment heading)))
            (should (equal "heading-id" (alist-get 'id (alist-get 'heading heading))))
            (should (equal '("Details") (alist-get 'outline (alist-get 'heading heading)))))
          (with-temp-buffer
            (insert-file-contents (expand-file-name "content/notes/source.md" directory))
            (let ((output (buffer-string)))
              (should (string-match-p (regexp-quote "[Target](id:target-id)") output))
              (should (string-match-p (regexp-quote "[Details](id:target-id#details)") output))
              (should (string-match-p (regexp-quote "[reference](id:unpublished-id)") output))
              (should (string-match-p "comments: true" output))
              (should (string-match-p (regexp-quote "/tags/example.html") output))
              (should (string-match-p (regexp-quote "slug: \"stable-source\"") output))
              (should (string-match-p (regexp-quote "previous_slugs: [\"old-source\"]") output))
              (should-not (string-match-p (regexp-quote directory) output))
              (should-not (string-match-p "relref" output)))))
      (dolist (file (list source target))
        (when-let* ((buffer (get-file-buffer file))) (kill-buffer buffer)))
      (delete-directory directory t))))

(ert-deftest berlin-attachments-keep-bytes-and-avoid-filename-collisions ()
  (let* ((directory (make-temp-file "berlin-attachments-" t))
         (info (list :hugo-base-dir directory))
         (one (expand-file-name "one/data.csv" directory))
         (two (expand-file-name "two/data.csv" directory))
         (plain (expand-file-name "download without extension" directory)))
    (unwind-protect
        (progn
          (make-directory (file-name-directory one) t)
          (make-directory (file-name-directory two) t)
          (with-temp-file one (insert "first"))
          (with-temp-file two (insert "second"))
          (with-temp-file plain (insert "download"))
          (let ((first-url (berlin-publish-attachment one info))
                (second-url (berlin-publish-attachment two info)))
            (should-not (equal first-url second-url))
            (should (equal first-url (berlin-publish-attachment one info)))
            (dolist (pair (list (cons one first-url) (cons two second-url)
                               (cons plain (berlin-publish-attachment plain info))))
              (should (string-prefix-p "/attachments/" (cdr pair)))
              (should (equal (berlin-file-sha256 (car pair))
                             (berlin-file-sha256
                              (expand-file-name
                               (concat "static" (url-unhex-string (cdr pair))) directory))))))
          (should (equal "https://example.com/image.png"
                         (berlin-publish-attachment "https://example.com/image.png" info)))
          (should-error (berlin-publish-attachment (expand-file-name "missing.pdf" directory) info)))
      (delete-directory directory t))))

(ert-deftest berlin-preview-is-metadata-and-publishes-its-attachment ()
  (let* ((directory (make-temp-file "berlin-preview-" t))
         (source (expand-file-name "source.org" directory))
         (image (expand-file-name "preview.svg" directory)))
    (unwind-protect
        (progn
          (with-temp-file image (insert "<svg xmlns=\"http://www.w3.org/2000/svg\"/>"))
          (with-temp-file source
            (insert ":PROPERTIES:\n:ID: preview-source\n:END:\n#+TITLE: Preview\n"
                    "#+BERLIN_PREVIEW: preview.svg\n"
                    "#+BERLIN_PREVIEW_ALT: A diagram: \"input\" & output\n"
                    "#+BERLIN_PREVIEW_SIZE: 320 224\n\nOnly body text.\n"))
          (let ((command-line-args-left (list directory "notes" source)))
            (berlin-ox-hugo-command nil))
          (let* ((relative (concat "attachments/" (berlin-file-sha256 image) "/preview.svg"))
                 (copy (expand-file-name (concat "static/" relative) directory)))
            (should (equal (berlin-file-sha256 image) (berlin-file-sha256 copy)))
            (with-temp-buffer
              (insert-file-contents (expand-file-name "content/notes/source.md" directory))
              (should (search-forward (concat "source: \"/" relative "\"") nil t))
              (goto-char (point-min))
              (should (search-forward "width: 320" nil t))
              (should (search-forward "height: 224" nil t))
              (should (search-forward "Only body text." nil t))
              (should-not (string-match-p "!\\[" (buffer-string))))))
      (when-let* ((buffer (get-file-buffer source))) (kill-buffer buffer))
      (delete-directory directory t))))

(ert-deftest berlin-preview-requires-complete-metadata ()
  (dolist (keywords '("#+BERLIN_PREVIEW: missing.svg\n"
                      "#+BERLIN_PREVIEW_ALT: Orphan description\n"
                      "#+BERLIN_PREVIEW: missing.svg\n#+BERLIN_PREVIEW_ALT: Example\n#+BERLIN_PREVIEW_SIZE: 0 224\n"))
    (with-temp-buffer
      (org-mode)
      (insert keywords)
      (should-error (berlin-ox-hugo-add-preview nil 'hugo)))))

(ert-deftest berlin-export-preserves-pinned-git-links-and-source-lines ()
  (let* ((directory (make-temp-file "berlin-git-export-" t))
         (source (expand-file-name "source.org" directory))
         (target "app@52425a3693b6147bf8f9a10b46e378e136b9f429:src/a%20b.rs#L2-L5"))
    (unwind-protect
        (progn
          (with-temp-file source
            (insert ":PROPERTIES:\n:ID: git-example\n:END:\n#+TITLE: Examples\n\n"
                    "* Hidden :noexport:\n[[git:private][No]]\n\n* Published\n"
                    "See [[git:" target "][the code]].\n\n"
                    "[[git-embed:" target "][The implementation]]\n\n"
                    "#+begin_src emacs-lisp :exports results\n(error \"Do not run Babel\")\n#+end_src\n"))
          (let ((command-line-args-left (list directory "notes" source)))
            (berlin-ox-hugo-command nil))
          (with-temp-buffer
            (insert-file-contents (expand-file-name "content/notes/source.md" directory))
            (let ((output (buffer-string)))
              (should-not (string-match-p "private" output))
              (should (string-match-p (regexp-quote (concat "[the code](<git:" target
                                                           "> \"berlin-org-line=10\")")) output))
              (should (string-match-p (regexp-quote (concat "[The implementation](<git-embed:" target
                                                           "> \"berlin-org-line=12\")")) output)))))
      (when-let* ((buffer (get-file-buffer source))) (kill-buffer buffer))
      (delete-directory directory t))))

(ert-deftest berlin-git-quotation-survives-a-rename ()
  (let* ((binary (getenv "BERLIN_TEST_BINARY"))
         (repository (getenv "BERLIN_TEST_REPOSITORY")))
    (skip-unless (and binary repository))
    (let* ((directory (make-temp-file "berlin-git-article-" t))
           (default-directory (file-name-as-directory directory))
           (process-environment (copy-sequence process-environment))
           (source (expand-file-name "note.org" directory)))
      (unwind-protect
          (cl-labels
              ((run (program &rest args)
                 (with-temp-buffer
                   (let ((status (apply #'call-process program nil t nil args)))
                     (unless (equal status 0)
                       (ert-fail (list program args status (buffer-string))))
                     (string-trim (buffer-string)))))
               (git (&rest args) (apply #'run "git" "-C" "sample" args))
               (publish ()
                 (run binary "check" "--pipeline" "site" "--json")
                 (run binary "build" "--pipeline" "site" "--production")))
            (setenv "BERLIN_DIR" directory)
            (setenv "BERLIN_THEME_DIR" (expand-file-name "themes" repository))
            (setenv "GIT_CONFIG_NOSYSTEM" "1")
            (setenv "GIT_CONFIG_GLOBAL" "/dev/null")
            (dolist (name '("GIT_AUTHOR_NAME" "GIT_AUTHOR_EMAIL"
                            "GIT_COMMITTER_NAME" "GIT_COMMITTER_EMAIL"))
              (setenv name nil))
            (setenv "GIT_AUTHOR_DATE" "2026-01-02T03:04:05Z")
            (setenv "GIT_COMMITTER_DATE" "2026-01-02T03:04:05Z")
            (make-directory "sample")
            (git "init" "-b" "main")
            (git "config" "user.name" "Test")
            (git "config" "user.email" "test@example.test")
            (with-temp-file "sample/lib.rs" (insert "// not quoted\nfn original() {}\n// end\n"))
            (git "add" "lib.rs")
            (git "commit" "-m" "First")
            (let* ((revision (git "rev-parse" "HEAD"))
                   (target (concat "lib@" revision ":lib.rs#L2-L3"))
                   (route (concat "projects/lib/src/" revision "/lib.rs.html")))
              (with-temp-file source
                (insert ":PROPERTIES:\n:ID: note\n:END:\n#+TITLE: Citation\n#+HUGO_SLUG: note\n#+DATE: 2026-01-03\n\n"
                        "See [[git:" target "][the function]].\n\n"
                        "[[git-embed:" target "][Implementation]]\n"))
              (with-temp-file "berlin.pipeline.rhai"
                (insert "pipeline org { output export_org(load_org(\"*.org\"), \"ox-hugo\", \"export\", \"notes\"); }\n"
                        "let c = catalog([documents(load_markdown(\"export/content/notes/*.md\")),"
                        "load_git(\"sample\", #{id:\"lib\",revision:\"refs/heads/main\",prefix:\"projects/lib\","
                        "pins:[#{commit:\"" revision "\",path:\"lib.rs\"}]})],"
                        "publication_options(#{source_site_url:\"https://example.test/berlin\"}));\n"
                        "pipeline site { output render_html(compose(c, notebook(#{repositories:[\"lib\"]})),"
                        "\"_site\",html_config(#{theme:\"@notebook\",url:\"https://example.test/berlin\"})); }"))
              (run binary "build" "--pipeline" "org")
              (publish)
              (git "mv" "lib.rs" "moved.rs")
              (git "commit" "-m" "Rename")
              (publish)
              (with-temp-buffer
                (insert-file-contents "_site/notes/note.html")
                (let ((html (buffer-string)))
                  (should (string-match-p (regexp-quote (concat "/berlin/" route "#L2-L3")) html))
                  (should (string-match-p "original" html))
                  (should-not (string-match-p "not quoted" html))
                  (should (string-match-p "data-line=\"2\"" html))
                  (should-not (string-match-p "git-embed:" html))))
              (with-temp-buffer
                (insert-file-contents (concat "_site/" route))
                (should (search-forward "/berlin/notes/note.html#bln-git-1" nil t)))
              ;; Invalid line ranges must refer back to the authored Org line,
              ;; regardless of the number of lines in exported front matter.
              (with-temp-buffer
                (insert-file-contents source)
                (search-forward "#L2-L3")
                (replace-match "#L2-L5")
                (write-region nil nil source nil 'silent))
              (run binary "build" "--pipeline" "org")
              (with-temp-buffer
                (should-not (zerop (call-process binary nil t nil "check" "--pipeline" "site" "--json")))
                (should (string-match-p "note (line 8)" (buffer-string)))
                (should (string-match-p "inclusive line range" (buffer-string))))))
        (delete-directory directory t)))))

;;; tests.el ends here
