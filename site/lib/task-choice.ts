/** The task pickers, from the top of the page down: the hero, the board and the chats. */
const groups = ["hero", "work", "task"];

/** Recognize any of the task pickers. */
export function isTask(input: EventTarget | null): input is HTMLInputElement {
  return input instanceof HTMLInputElement && groups.includes(input.name);
}

// The native groups keep focus local. Mirror a choice without clicking the
// other controls, which would move the reader to a different section.
function syncTasks(input: EventTarget | null) {
  if (!isTask(input)) return;
  for (const group of groups) {
    const other = document.getElementById(group + "-" + input.value);
    if (other instanceof HTMLInputElement) other.checked = true;
  }
}

/** Keep the task pickers in sync even if motion never loads. */
export function mirrorTasks(page: HTMLElement) {
  // A native radio may already have changed before React attached the effect.
  const early = groups.map((name) => `[name="${name}"]:checked:not(:default)`).join();
  syncTasks(page.querySelector(early));
  const mirror = (event: Event) => syncTasks(event.target);
  page.addEventListener("change", mirror);
  return () => page.removeEventListener("change", mirror);
}
