// Local enhancements only: sharing links work without JavaScript or platform SDKs.
(() => {
  const page = document.querySelector(".study-page");
  const utilities = page?.querySelector(".article-utilities");
  if (!utilities) return;

  const button = utilities.querySelector(".article-copy-link");
  const status = utilities.querySelector(".article-action-status");
  const url = utilities.dataset.articleUrl;
  if (!button || !status || !url || !navigator.clipboard?.writeText) return;
  button.hidden = false;
  button.addEventListener("click", async () => {
    button.disabled = true;
    status.textContent = "";
    try {
      await navigator.clipboard.writeText(url);
      status.textContent = "Link copied.";
    } catch {
      status.textContent = "Could not copy. Copy the address from your browser.";
    } finally {
      button.disabled = false;
    }
  });
})();
