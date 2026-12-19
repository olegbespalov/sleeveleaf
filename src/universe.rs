use crate::catalog::Printing;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Franchise {
    AssassinsCreed,
    Avatar,
    DoctorWho,
    DungeonsAndDragons,
    Fallout,
    FinalFantasy,
    Godzilla,
    JurassicWorld,
    Marvel,
    MiddleEarth,
    StarTrek,
    StrangerThings,
    TeenageMutantNinjaTurtles,
    Transformers,
    Warhammer40000,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Universe {
    Magic,
    Unknown,
    #[serde(untagged)]
    Crossover(Franchise),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UniverseFilter {
    #[default]
    Any,
    Magic,
    Crossovers,
    Unknown,
    #[serde(untagged)]
    Franchise(Franchise),
}

impl UniverseFilter {
    pub fn accepts(self, printing: &Printing) -> bool {
        self == Self::Any || self.accepts_universe(classify(printing))
    }

    pub fn accepts_universe(self, universe: Universe) -> bool {
        self == Self::Any
            || match universe {
                Universe::Magic => self == Self::Magic,
                Universe::Crossover(franchise) => {
                    self == Self::Crossovers || self == Self::Franchise(franchise)
                }
                Universe::Unknown => self == Self::Unknown,
            }
    }
}

pub fn classify(printing: &Printing) -> Universe {
    classify_position(&printing.set, printing.collector_number())
}

fn classify_position(set: &str, number: Option<&str>) -> Universe {
    use Franchise as F;
    use Universe::{Crossover, Magic, Unknown};

    match set {
        "acr" | "tacr" => Crossover(F::AssassinsCreed),
        "tla" | "tle" | "ttla" | "ttle" => Crossover(F::Avatar),
        "who" | "twho" | "pwho" => Crossover(F::DoctorWho),
        "afr" | "afc" | "tafr" | "tafc" | "pafr" | "clb" | "tclb" | "pclb" => {
            Crossover(F::DungeonsAndDragons)
        }
        "pip" | "tpip" => Crossover(F::Fallout),
        "fin" | "fic" | "fca" | "tfin" | "tfic" | "pfin" => Crossover(F::FinalFantasy),
        "rex" => Crossover(F::JurassicWorld),
        "spm" | "spe" | "tspm" | "pspm" | "msh" => Crossover(F::Marvel),
        "ltr" | "ltc" | "tltr" | "tltc" | "pltr" | "hob" => Crossover(F::MiddleEarth),
        "trk" | "trc" | "sds" | "ttrk" | "ttrc" | "ptrk" => Crossover(F::StarTrek),
        "tmt" | "tmc" | "pza" | "ttmt" | "ttmc" | "ptmt" => Crossover(F::TeenageMutantNinjaTurtles),
        "bot" => Crossover(F::Transformers),
        "40k" | "t40k" => Crossover(F::Warhammer40000),
        // Ikoria uses different collector numbers for the licensed treatments.
        "iko" => match number.and_then(|number| number.parse::<u16>().ok()) {
            Some(275 | 370..=387) => Crossover(F::Godzilla),
            Some(1..=274 | 276..=369) => Magic,
            _ => Unknown,
        },
        // This set code covers many unrelated drops. Never classify it wholesale.
        "sld" => match number.and_then(|number| number.parse::<u16>().ok()) {
            Some(340..=348) => Crossover(F::StrangerThings),
            _ => Unknown,
        },
        // Established paper Magic sets and their explicitly known companions.
        // Do not infer this from set type, name, release year, or a code prefix.
        "lea" | "leb" | "2ed" | "arn" | "atq" | "3ed" | "leg" | "drk" | "fem" | "4ed" | "ice"
        | "chr" | "hml" | "all" | "mir" | "vis" | "5ed" | "por" | "wth" | "tmp" | "sth" | "exo"
        | "p02" | "usg" | "ulg" | "6ed" | "uds" | "ptk" | "s99" | "s00" | "itp" | "mmq" | "nem"
        | "pcy" | "inv" | "pls" | "7ed" | "apc" | "ody" | "tor" | "jud" | "ons" | "lgn" | "scg"
        | "8ed" | "mrd" | "dst" | "5dn" | "chk" | "bok" | "sok" | "9ed" | "rav" | "gpt" | "dis"
        | "csp" | "tsp" | "tsb" | "plc" | "fut" | "10e" | "lrw" | "mor" | "shm" | "eve" | "ala"
        | "con" | "arb" | "m10" | "zen" | "wwk" | "roe" | "m11" | "som" | "mbs" | "nph" | "m12"
        | "isd" | "dka" | "avr" | "m13" | "rtr" | "gtc" | "dgm" | "m14" | "ths" | "bng"
        | "tbng" | "jou" | "m15" | "ktk" | "frf" | "dtk" | "ori" | "bfz" | "ogw" | "soi"
        | "emn" | "kld" | "aer" | "akh" | "hou" | "xln" | "rix" | "dom" | "m19" | "grn" | "rna"
        | "trna" | "war" | "mh1" | "h1r" | "m20" | "eld" | "thb" | "c20" | "m21" | "jmp"
        | "znr" | "znc" | "zne" | "cmr" | "khm" | "khc" | "stx" | "sta" | "c21" | "mh2" | "h2r"
        | "mid" | "smid" | "tmid" | "mic" | "vow" | "voc" | "dbl" | "neo" | "nec" | "snc"
        | "ncc" | "dmu" | "dmc" | "bro" | "brc" | "brr" | "j22" | "one" | "onc" | "mom" | "moc"
        | "mul" | "mat" | "woe" | "woc" | "wot" | "lci" | "lcc" | "mkm" | "tmkm" | "mkc"
        | "otj" | "totj" | "otc" | "otp" | "big" | "mh3" | "m3c" | "blb" | "blc" | "dsk"
        | "dsc" | "fdn" | "j25" | "dft" | "drc" | "tdft" | "tdm" | "tdc" | "eoe" | "eoc"
        | "eos" | "ecl" | "ecc" | "sos" | "soc" | "soa" | "tsos" | "fra" | "tfra" | "ugl"
        | "unh" | "ust" | "tust" | "slx" => Magic,
        _ => Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn companions_share_a_franchise_but_mixed_sets_use_the_collector_number() {
        for (codes, franchise) in [
            (["tmt", "tmc", "pza"], Franchise::TeenageMutantNinjaTurtles),
            (["trk", "trc", "sds"], Franchise::StarTrek),
        ] {
            for code in codes {
                assert_eq!(
                    classify_position(code, None),
                    Universe::Crossover(franchise)
                );
            }
        }
        assert_eq!(classify_position("iko", Some("274")), Universe::Magic);
        assert_eq!(
            classify_position("iko", Some("275")),
            Universe::Crossover(Franchise::Godzilla)
        );
        assert_eq!(classify_position("iko", Some("276")), Universe::Magic);
        assert_eq!(
            classify_position("iko", Some("387")),
            Universe::Crossover(Franchise::Godzilla)
        );
        assert_eq!(classify_position("iko", None), Universe::Unknown);
        assert_eq!(
            classify_position("sld", Some("348")),
            Universe::Crossover(Franchise::StrangerThings)
        );
        assert_eq!(classify_position("sld", Some("349")), Universe::Unknown);
        assert_eq!(classify_position("new", Some("1")), Universe::Unknown);
        assert_eq!(classify_position("", None), Universe::Unknown);
    }
}
