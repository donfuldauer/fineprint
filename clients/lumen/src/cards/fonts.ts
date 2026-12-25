// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import "@fontsource-variable/cinzel";
import "@fontsource-variable/manrope";
import "@fontsource/spectral/400.css";
import "@fontsource/spectral/400-italic.css";
import "@fontsource/spectral/600.css";

export const TITLE = '"Cinzel Variable", Cinzel, Georgia, serif';
export const BODY = 'Spectral, Georgia, serif';
export const UI = '"Manrope Variable", Manrope, system-ui, sans-serif';

let ready: Promise<void> | undefined;

/** Resolves when canvas text can use the real faces. Never rejects. */
export function fontsReady(): Promise<void> {
  ready ??= Promise.all([
    `700 32px ${TITLE}`, `900 32px ${TITLE}`, `400 32px ${BODY}`, `italic 400 32px ${BODY}`,
    `600 32px ${BODY}`, `800 32px ${UI}`, `600 32px ${UI}`,
  ].map((f) => document.fonts.load(f, "Ag0"))).then(() => {}, () => {});
  return ready;
}
