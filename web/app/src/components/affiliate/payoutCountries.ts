import { countryDisplayName } from "../dashboard/audienceLogic";

// Every ISO 3166-1 alpha-2 country. Stripe decides which it can pay out to
// from the program's account, so the server passes its refusal back instead of
// this list guessing it.
const COUNTRY_CODES =
  "AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ BR BS BT BV BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM DO DZ EC EE EG EH ER ES ET FI FJ FK FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS GT GU GW GY HK HM HN HR HT HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ MR MS MT MU MV MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG UM US UY UZ VA VC VE VG VI VN VU WF WS YE YT ZA ZM ZW";

export type CountryOption = { code: string; name: string };

let options: CountryOption[] | undefined;

/** Every country by its English name, for choosing where payouts go. */
export function payoutCountryOptions(): CountryOption[] {
  options ??= COUNTRY_CODES.split(" ")
    .map((code) => ({ code, name: countryDisplayName(code) }))
    .sort((left, right) => left.name.localeCompare(right.name));
  return options;
}

/** The reader's own country from their browser language, when it names one we list. */
export function browserCountry(): string {
  const region = navigator.language.split("-")[1]?.toUpperCase() ?? "";
  return COUNTRY_CODES.split(" ").includes(region) ? region : "";
}
