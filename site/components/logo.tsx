// Glint's logo, drawn inline so the page's CSS can color it: the wordmark in the logo's black
// (white in dark), and each facet of the gem in the accent's shade of the number its emerald facet
// has in brand/logo-on-light.svg (`gem-900` is `--a900` …). A facet's class sets its `color`, which
// its fill and, where the file strokes it, its stroke take through currentColor. The sparkle stays
// white. Classes, not style attributes, because the CSP allows none. test_look.py checks the shapes
// against the logo file.
export function Logo() {
  return (
    <svg viewBox="72 -786 3466 976" width={78} height={22} aria-hidden="true" focusable="false">
      <path className="wm" d="M152 180V76H307Q351 76 375 52.5Q399 29 399 -11V-44L401 -130Q384 -84 346.5 -58.5Q309 -33 255 -33Q171 -33 121.5 -89.5Q72 -146 72 -243V-350Q72 -446 121.5 -503Q171 -560 255 -560Q309 -560 346.5 -534.5Q384 -509 401 -462V-550H523V-8Q523 79 465.5 129.5Q408 180 309 180ZM297 -140Q345 -140 371.5 -168.5Q398 -197 398 -248V-344Q398 -395 371.5 -423.5Q345 -452 297 -452Q249 -452 223 -424.5Q197 -397 197 -348V-244Q197 -195 223 -167.5Q249 -140 297 -140Z M969 0Q887 0 837.5 -49Q788 -98 788 -178V-617H607V-730H913V-181Q913 -150 930.5 -131.5Q948 -113 978 -113H1139V0Z M1236 0V-113H1424V-437H1256V-550H1549V-113H1718V0ZM1478 -642Q1440 -642 1418 -661.5Q1396 -681 1396 -714Q1396 -747 1418 -766.5Q1440 -786 1478 -786Q1516 -786 1538 -766.5Q1560 -747 1560 -714Q1560 -681 1538 -661.5Q1516 -642 1478 -642Z M1817 0V-550H1939V-447Q1949 -499 1988 -529.5Q2027 -560 2087 -560Q2168 -560 2216.5 -506Q2265 -452 2265 -361V0H2140V-346Q2140 -397 2113.5 -424.5Q2087 -452 2042 -452Q1995 -452 1968.5 -424Q1942 -396 1942 -344V0Z M2675 0Q2598 0 2552.5 -44.5Q2507 -89 2507 -165V-437H2355V-550H2507V-705H2633V-550H2852V-437H2633V-168Q2633 -144 2646.5 -128.5Q2660 -113 2684 -113H2847V0Z" />
      <g id="glint-cut" transform="translate(2980,-740) scale(9.3)">
        <polygon className="gem-600" points="15,0 45,0 60,15 60,85 45,100 15,100 0,85 0,15" fill="currentColor" />
        <polygon className="gem-300" points="15,0 45,0 39.2,14 20.8,14" fill="currentColor" stroke="currentColor" strokeWidth="0.35" strokeLinejoin="round" />
        <polygon className="gem-600" points="45,0 60,15 46,20.8 39.2,14" fill="currentColor" stroke="currentColor" strokeWidth="0.35" strokeLinejoin="round" />
        <polygon className="gem-800" points="60,15 60,85 46,79.2 46,20.8" fill="currentColor" stroke="currentColor" strokeWidth="0.35" strokeLinejoin="round" />
        <polygon className="gem-900" points="60,85 45,100 39.2,86 46,79.2" fill="currentColor" stroke="currentColor" strokeWidth="0.35" strokeLinejoin="round" />
        <polygon className="gem-800" points="45,100 15,100 20.8,86 39.2,86" fill="currentColor" stroke="currentColor" strokeWidth="0.35" strokeLinejoin="round" />
        <polygon className="gem-600" points="15,100 0,85 14,79.2 20.8,86" fill="currentColor" stroke="currentColor" strokeWidth="0.35" strokeLinejoin="round" />
        <polygon className="gem-300" points="0,85 0,15 14,20.8 14,79.2" fill="currentColor" stroke="currentColor" strokeWidth="0.35" strokeLinejoin="round" />
        <polygon className="gem-200" points="0,15 15,0 20.8,14 14,20.8" fill="currentColor" stroke="currentColor" strokeWidth="0.35" strokeLinejoin="round" />
        <polygon className="gem-500" points="20.8,14 39.2,14 46,20.8 46,79.2 39.2,86 20.8,86 14,79.2 14,20.8" fill="currentColor" />
        <path d="M17.4,5.4Q18.6,16.2 29.4,17.4Q18.6,18.6 17.4,29.4Q16.2,18.6 5.4,17.4Q16.2,16.2 17.4,5.4Z" fill="#fff" />
      </g>
    </svg>
  );
}
