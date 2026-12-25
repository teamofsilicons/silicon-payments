// Countries: the list people choose from, and the numbers the world map's shapes are known by.
import codes from "i18n-iso-countries/codes.json";
import { country } from "./api";

/** ISO 3166-1 numeric id (as world-atlas names its shapes) to the two letter code. */
export const byNumber = new Map<string, string>((codes as string[][]).map(([two, , number]) => [number, two]));
export const countries = (codes as string[][])
  .map(([two]) => ({ value: two, label: country(two) }))
  .filter(option => option.label !== option.value)
  .sort((a, b) => a.label.localeCompare(b.label));
/** A first guess at where someone is, from their clock and their browser's language. They can always change it. */
export const guess = () => {
  // Many browsers in India are set to US or UK English, which would show a foreign price without UPI or GST.
  if (/^Asia\/(Kolkata|Calcutta)$/.test(Intl.DateTimeFormat().resolvedOptions().timeZone)) return "IN";
  const region = navigator.language.split("-")[1]?.toUpperCase();
  return region && countries.some(c => c.value === region) ? region : "US";
};
