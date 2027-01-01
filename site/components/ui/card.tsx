// shadcn's Card: the one surface of the site, with the border, the corners, the ground and the shadow of the style the
// visitor picks (app/parts.css). As `buttonVariants`, `cardVariants` is for whatever element the card is: a link, a list's
// item, a section. It needs no library: the release notes draw cards in the browser.

/** `padding: "none"` is for a card whose parts reach its edges. */
export const cardVariants = ({ padding = "default" }: { padding?: "default" | "none" } = {}) =>
  padding === "none" ? "box" : "box pad";
