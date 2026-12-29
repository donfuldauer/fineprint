# Differences from the web version

The goal is that nobody has to look twice to take this version for the [web version](../lumen/README.md).
Both were compared picture by picture at the same seeds and decisions, mostly with software rendering.
What still differs is listed here with its reason. The architecture is in [DESIGN.md](DESIGN.md).

## Interface

| Difference | Reason |
|---|---|
| Formats, player counts and gallery filters wrap into rows | The web version lets them run out of the window or scroll sideways, which hides choices |
| Settings has display modes and resolutions, and the menu has Exit | A browser has its own |
| Scroll bars are visible | They show that a page goes on, and a mouse can drag them |
| Some texts are up to 3 % wider or narrower | The theme stores font sizes as whole numbers |
| Headings can break at other words | Godot has no balanced line breaks |
| Counts of zero are upright, not italic | The italic comes from a web style that is meant for empty lists |
| With five or more opponents the name plates use two rows | Names stay beside the portraits and readable |
| On phones, opponents also show their graveyard count and full name, and the own name plate sits about 35 px higher | There is room for the first. The second is not adjusted yet |
| Long names on turn banners shrink | In the web version they run past the edge of a phone |
| Wide decisions are more compact on landscape phones | Cards and buttons fit without scrolling in more cases |
| The glow around the title while loading and around a chosen treatment is slightly wider | Both use the blurred box of the shared style |
| Loading has one more step, "Lighting the candles" | It draws every material once, so that the picture doesn't stop when one is first seen |

## Match and effects

| Difference | Reason |
|---|---|
| Medium quality smooths edges with SMAA, the web version with FXAA | Godot has it built in |
| Sparks, petals, splinters, rain, lightning, blinks and idle gestures differ from run to run | Each version has its own random numbers. Amounts, sizes, colors and timing follow the same rules |
| Companions react to clicks on their body only | The web version also counts the glow around them, which covers things behind |
| Shadows of cards and companions have slightly harder edges | Another shadow filter |
| Quick pokes blend a companion's gestures over 0.1 s | The gestures are recorded clips. The web version computes them every frame |
| A menu companion can appear a moment after the menu | It loads in the background |

## Places

| Difference | Reason |
|---|---|
| Vesper Court: lamps and candles differ by 3 to 11 % in how light falls off, and light shafts look slightly weaker during a sweep | Godot's lamps have a fixed formula. The cause of the second is not known |
| Vesper Court: a pinnacle's shadow shows on the left cloister wall in close views | The shadow area reaches further |
| Neon: reflections on the wet deck are slightly softer near the horizon | The skyline is a baked picture |
| Meridian: waves over the table run about one frame ahead | Cause not known |

## Not compared

- Sound by ear. The names, times and volumes of all sounds are the same in the code.
- Screen readers.
