//! Searching pictures in French. The model that compares words with pictures only knows English, so
//! the words people use to describe what a picture shows are put into English first: "voiture rouge"
//! becomes "red car". Words it does not know, such as names, stay as they are.

/// Several words that mean one thing, looked for first.
const PHRASES: &[(&str, &str)] = &[
    ("coucher de soleil", "sunset"),
    ("lever de soleil", "sunrise"),
    ("capture d ecran", "screenshot"),
    ("jeu video", "video game"),
    ("dessin anime", "cartoon"),
    ("salle de bain", "bathroom"),
    ("salle de classe", "classroom"),
    ("voiture de course", "race car"),
    ("site web", "website"),
    ("feu d artifice", "fireworks"),
    ("arc en ciel", "rainbow"),
    ("pomme de terre", "potato"),
    ("bord de mer", "seaside"),
    ("pleine lune", "full moon"),
    ("ciel etoile", "starry sky"),
];

/// Words that come after the thing they describe in French, and before it in English.
const DESCRIBING: &[&str] = &[
    "red", "blue", "green", "yellow", "black", "white", "gray", "orange", "pink", "purple", "brown", "gold", "silver",
    "dark", "bright", "empty", "full", "round", "square", "snowy", "sunny", "wet", "cloudy", "old", "new",
    "small", "big", "beautiful",
];

const WORDS: &[(&str, &str)] = &[
    // colours and how things look
    ("rouge", "red"), ("bleu", "blue"), ("vert", "green"), ("jaune", "yellow"), ("noir", "black"), ("blanc", "white"),
    ("gris", "gray"), ("orange", "orange"), ("rose", "pink"), ("violet", "purple"), ("marron", "brown"), ("brun", "brown"),
    ("dore", "gold"), ("argente", "silver"), ("sombre", "dark"), ("clair", "bright"), ("lumineux", "bright"),
    ("vide", "empty"), ("plein", "full"), ("rond", "round"), ("carre", "square"), ("enneige", "snowy"),
    ("ensoleille", "sunny"), ("mouille", "wet"), ("nuageux", "cloudy"), ("vieux", "old"), ("ancien", "old"),
    ("nouveau", "new"), ("petit", "small"), ("grand", "big"), ("gros", "big"), ("beau", "beautiful"), ("joli", "pretty"),
    // nature
    ("foret", "forest"), ("arbre", "tree"), ("bois", "woods"), ("mer", "sea"), ("ocean", "ocean"), ("plage", "beach"),
    ("montagne", "mountain"), ("colline", "hill"), ("ciel", "sky"), ("nuage", "cloud"), ("soleil", "sun"),
    ("lune", "moon"), ("etoile", "star"), ("neige", "snow"), ("pluie", "rain"), ("orage", "storm"), ("fleur", "flower"),
    ("herbe", "grass"), ("lac", "lake"), ("riviere", "river"), ("fleuve", "river"), ("cascade", "waterfall"),
    ("desert", "desert"), ("ile", "island"), ("nuit", "night"), ("jour", "day"), ("feu", "fire"), ("eau", "water"),
    ("pierre", "stone"), ("roche", "rock"), ("sable", "sand"), ("champ", "field"), ("jardin", "garden"),
    ("parc", "park"), ("paysage", "landscape"), ("glace", "ice"), ("vague", "wave"), ("grotte", "cave"),
    ("volcan", "volcano"), ("palmier", "palm tree"), ("feuille", "leaf"), ("automne", "autumn"), ("hiver", "winter"),
    ("ete", "summer"), ("printemps", "spring"),
    // animals
    ("chat", "cat"), ("chaton", "kitten"), ("chien", "dog"), ("chiot", "puppy"), ("cheval", "horse"),
    ("oiseau", "bird"), ("poisson", "fish"), ("vache", "cow"), ("tigre", "tiger"), ("ours", "bear"), ("loup", "wolf"),
    ("lapin", "rabbit"), ("serpent", "snake"), ("singe", "monkey"), ("elephant", "elephant"), ("papillon", "butterfly"),
    ("canard", "duck"), ("poule", "chicken"), ("mouton", "sheep"), ("cochon", "pig"), ("renard", "fox"),
    ("requin", "shark"), ("dauphin", "dolphin"), ("baleine", "whale"), ("araignee", "spider"), ("abeille", "bee"),
    ("dragon", "dragon"), ("dinosaure", "dinosaur"), ("animal", "animal"), ("animaux", "animals"),
    // getting around
    ("voiture", "car"), ("camion", "truck"), ("velo", "bicycle"), ("moto", "motorcycle"), ("avion", "airplane"),
    ("bateau", "boat"), ("navire", "ship"), ("train", "train"), ("bus", "bus"), ("metro", "subway"),
    ("route", "road"), ("rue", "street"), ("pont", "bridge"), ("fusee", "rocket"), ("helicoptere", "helicopter"),
    // places
    ("ville", "city"), ("village", "village"), ("maison", "house"), ("batiment", "building"), ("immeuble", "building"),
    ("chateau", "castle"), ("eglise", "church"), ("cuisine", "kitchen"), ("chambre", "bedroom"),
    ("salon", "living room"), ("bureau", "office"), ("ecole", "school"), ("magasin", "shop"),
    ("restaurant", "restaurant"), ("hopital", "hospital"), ("gare", "train station"), ("aeroport", "airport"),
    ("stade", "stadium"), ("piscine", "swimming pool"), ("tour", "tower"), ("musee", "museum"),
    // people
    ("homme", "man"), ("femme", "woman"), ("enfant", "child"), ("bebe", "baby"), ("fille", "girl"),
    ("garcon", "boy"), ("gens", "people"), ("personne", "person"), ("visage", "face"), ("main", "hand"),
    ("groupe", "group"), ("foule", "crowd"), ("joueur", "player"), ("ami", "friend"), ("famille", "family"),
    ("soldat", "soldier"), ("personnage", "character"),
    // things
    ("telephone", "phone"), ("portable", "phone"), ("ordinateur", "computer"), ("ecran", "screen"),
    ("clavier", "keyboard"), ("souris", "mouse"), ("livre", "book"), ("table", "table"), ("chaise", "chair"),
    ("lit", "bed"), ("porte", "door"), ("fenetre", "window"), ("lampe", "lamp"), ("horloge", "clock"),
    ("montre", "watch"), ("sac", "bag"), ("chaussure", "shoe"), ("vetement", "clothes"), ("robe", "dress"),
    ("chapeau", "hat"), ("lunettes", "glasses"), ("cle", "key"), ("argent", "money"), ("carte", "map"),
    ("graphique", "chart"), ("tableau", "painting"), ("dessin", "drawing"), ("jeu", "game"), ("film", "movie"),
    ("texte", "text"), ("bouton", "button"), ("arme", "weapon"), ("epee", "sword"), ("ballon", "ball"),
    ("guitare", "guitar"), ("piano", "piano"), ("musique", "music"), ("cadeau", "gift"), ("bougie", "candle"),
    ("drapeau", "flag"), ("affiche", "poster"), ("image", "picture"), ("photo", "photo"),
    // food
    ("pizza", "pizza"), ("gateau", "cake"), ("pain", "bread"), ("fruit", "fruit"), ("pomme", "apple"),
    ("banane", "banana"), ("fraise", "strawberry"), ("cafe", "coffee"), ("the", "tea"), ("boisson", "drink"),
    ("biere", "beer"), ("vin", "wine"), ("bouteille", "bottle"), ("verre", "glass"), ("assiette", "plate"),
    ("nourriture", "food"), ("repas", "meal"), ("viande", "meat"), ("salade", "salad"), ("fromage", "cheese"),
    ("chocolat", "chocolate"), ("crepe", "pancake"), ("oeuf", "egg"),
    // moments
    ("fete", "party"), ("anniversaire", "birthday"), ("mariage", "wedding"), ("noel", "christmas"),
    ("concert", "concert"), ("match", "match"), ("football", "soccer"), ("sport", "sport"), ("voyage", "travel"),
    ("vacances", "holiday"),
];

/// Words that only join others: left out, as the English model has its own.
const JOINING: &[&str] = &[
    "le", "la", "les", "l", "un", "une", "des", "de", "du", "d", "au", "aux", "en", "et", "avec", "sur", "sous",
    "dans", "a", "pour", "par", "ou", "mon", "ma", "mes", "son", "sa", "ses", "ce", "cette", "ces",
];

/// The forms a word can take, from the one it was written in: plural, then feminine.
fn forms(word: &str) -> Vec<String> {
    let mut out = vec![word.to_owned()];
    let special = match word {
        "blanche" | "blanches" => Some("blanc"),
        "belle" | "belles" | "beaux" => Some("beau"),
        "vieille" | "vieilles" => Some("vieux"),
        "nouvelle" | "nouvelles" | "nouveaux" => Some("nouveau"),
        "grosse" | "grosses" => Some("gros"),
        "chevaux" => Some("cheval"),
        "yeux" => Some("oeil"),
        _ => None,
    };
    if let Some(s) = special {
        out.push(s.into());
    }
    let singular = word.strip_suffix('s').or_else(|| word.strip_suffix('x')).unwrap_or(word);
    out.push(singular.into());
    if let Some(masculine) = singular.strip_suffix('e') {
        out.push(masculine.into());
    }
    out
}

fn english_of(word: &str) -> Option<&'static str> {
    forms(word).iter().find_map(|f| WORDS.iter().find(|(fr, _)| fr == f).map(|(_, en)| *en))
}

/// Puts a search for what pictures show into English, where its words are known.
pub fn to_english(query: &str) -> String {
    // Lowercase, without accents, and apostrophes as spaces: "l'arbre" is "l arbre".
    let plain: String = query
        .to_lowercase()
        .chars()
        .map(|c| if c == '\'' || c == '’' || c == '-' { ' ' } else { crate::fuzzy::base_letter(c) })
        .collect();
    let mut text = format!(" {} ", plain.split_whitespace().collect::<Vec<_>>().join(" "));
    for (fr, en) in PHRASES {
        text = text.replace(&format!(" {fr} "), &format!(" {} ", en.replace(' ', "_")));
    }
    let mut words: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        if JOINING.contains(&word) {
            continue;
        }
        let english = if word.contains('_') { word.replace('_', " ") } else { english_of(word).unwrap_or(word).to_owned() };
        // "voiture rouge": the colour goes first in English.
        if DESCRIBING.contains(&english.as_str()) && words.last().is_some_and(|w| !DESCRIBING.contains(&w.as_str())) {
            let at = words.len() - 1;
            words.insert(at, english);
        } else {
            words.push(english);
        }
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::to_english;

    #[test]
    fn french_searches_become_english() {
        assert_eq!(to_english("voiture rouge"), "red car");
        assert_eq!(to_english("Forêt la nuit"), "forest night");
        assert_eq!(to_english("des chats noirs"), "black cat");
        assert_eq!(to_english("coucher de soleil sur la plage"), "sunset beach");
        assert_eq!(to_english("une maison blanche"), "white house");
        assert_eq!(to_english("l'arbre"), "tree");
        assert_eq!(to_english("capture d'écran d'un jeu vidéo"), "screenshot video game");
        // Names and words it does not know stay.
        assert_eq!(to_english("Minecraft montagne"), "minecraft mountain");
    }
}
