//! The languages of the desktop, and the only place with the texts that a
//! person reads. What goes to the serial port is for the lanes and stays in
//! English, whatever the person chose.
//!
//! Every letter here is in the shipped font, which has Latin-1 and little more:
//! there is no `œ`. A `{}` is a hole that [`fill`] fills, in order.

use core::fmt::{self, Display, Write};

use user_app::Text;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Lang {
    /// Also when nothing was chosen. No system call tells which language the
    /// keyboard is for.
    #[default]
    English,
    Spanish,
    French,
}

impl Lang {
    /// Top to bottom in the settings.
    pub const ALL: [Lang; 3] = [Lang::English, Lang::Spanish, Lang::French];

    /// In the language itself, so that whoever reads only that one finds it.
    pub const fn name(self) -> &'static str {
        match self {
            Lang::English => "English",
            Lang::Spanish => "Español",
            Lang::French => "Français",
        }
    }

    /// How the choice is saved.
    pub const fn code(self) -> &'static str {
        match self {
            Lang::English => "en",
            Lang::Spanish => "es",
            Lang::French => "fr",
        }
    }

    /// The language with exactly this code.
    pub fn parse(code: &[u8]) -> Option<Self> {
        let mut all = Self::ALL.into_iter();
        all.find(|lang| lang.code().as_bytes() == code)
    }

    /// The one below in the settings; after the last comes the first.
    pub(crate) fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }

    pub const fn texts(self) -> &'static Texts {
        match self {
            Lang::English => &ENGLISH,
            Lang::Spanish => &SPANISH,
            Lang::French => &FRENCH,
        }
    }
}

/// Every text of the desktop in one language.
pub struct Texts {
    pub home_title: &'static str,
    pub home_help: &'static str,
    pub tab_hint: &'static str,
    pub no_programs: &'static str,
    pub open: &'static str,
    pub more: &'static str,
    pub unavailable: &'static str,

    pub power_off: &'static str,
    pub suspend: &'static str,
    pub settings: &'static str,
    pub power_off_now: &'static str,
    pub yes: &'static str,
    pub no: &'static str,

    pub section_ssh: &'static str,
    pub section_drivers: &'static str,
    pub section_logs: &'static str,
    pub section_language: &'static str,
    pub ssh_switch: &'static str,
    pub ssh_running: &'static str,
    pub ssh_stopped: &'static str,
    pub ssh_unavailable: &'static str,
    pub fetch_key: &'static str,
    pub fetch_note: &'static str,
    pub log_switch: &'static str,
    pub no_log: &'static str,
    pub log_off: &'static str,
    pub no_devices: &'static str,
    /// With the errno.
    pub devices_error: &'static str,
    /// What `driver_info` says of a device, by its number.
    pub device_states: [&'static str; 4],

    pub steps_title: &'static str,
    pub retry: &'static str,

    /// With the program and the folder.
    pub ask_folder: &'static str,
    pub allow_once: &'static str,
    pub allow_always: &'static str,
    pub always_note: &'static str,
    pub documents: &'static str,
    pub downloads: &'static str,

    /// With the program.
    pub opening: &'static str,
    pub slow: &'static str,
    pub crashed: &'static str,
    pub ended: &'static str,
    pub silent: &'static str,
    /// With the row of the menu.
    pub not_yet: &'static str,
    /// With the errno.
    pub cannot_power_off: &'static str,
    pub cannot_switch_ssh: &'static str,
    pub cannot_save_language: &'static str,
    pub no_menu: &'static str,
    pub no_room_for_settings: &'static str,
    pub retrying: &'static str,
    pub cannot_retry: &'static str,
    /// With the program and one of the reasons below.
    pub refused: &'static str,
    pub too_many: &'static str,
    pub too_big: &'static str,
    pub damaged: &'static str,
    pub not_found: &'static str,
    pub no_memory: &'static str,
    pub disk_error: &'static str,
    /// With the errno.
    pub other_error: &'static str,
}

static ENGLISH: Texts = Texts {
    home_title: "No program is open",
    home_help: "Click + to see the programs, or press 1 to 9 to open one.",
    tab_hint: "Tab: next tab",
    no_programs: "No programs",
    open: "open",
    more: "More programs",
    unavailable: "not available",

    power_off: "Power off",
    suspend: "Suspend",
    settings: "Settings",
    power_off_now: "Power off now?",
    yes: "Yes",
    no: "No",

    section_ssh: "SSH server",
    section_drivers: "Drivers",
    section_logs: "Logs",
    section_language: "Language",
    ssh_switch: "Enable",
    ssh_running: "Running, on port 22",
    ssh_stopped: "Stopped until the next start",
    ssh_unavailable: "This system started without an SSH server",
    fetch_key: "Fetch public key",
    fetch_note: "Available when the account has a key",
    log_switch: "Show the log in real time",
    no_log: "No lines yet",
    log_off: "The log is off",
    no_devices: "No devices",
    devices_error: "The devices cannot be read (error {})",
    device_states: ["detected", "loaded", "working", "no driver"],

    steps_title: "What the system is doing",
    retry: "Retry",

    ask_folder: "Allow {} to use {}?",
    allow_once: "Allow once",
    allow_always: "Always allow",
    always_note: "Always allow: waiting for the settings registry",
    documents: "Documents",
    downloads: "Downloads",

    opening: "Opening {}…",
    slow: "{} is not responding…",
    crashed: "{} failed and was closed.",
    ended: "{} has closed.",
    silent: "{} did not respond and was closed.",
    not_yet: "{}: not available yet.",
    cannot_power_off: "The computer cannot be turned off (error {}).",
    cannot_switch_ssh: "The SSH server cannot be changed (error {}).",
    cannot_save_language: "The language cannot be saved (error {}).",
    no_menu: "The list of programs cannot be shown (error {}).",
    no_room_for_settings: "Cannot open Settings: too many tabs are open. Close one.",
    retrying: "Trying again…",
    cannot_retry: "Cannot try again now",
    refused: "Cannot open {}: {}",
    too_many: "too many programs are open. Close one.",
    too_big: "the program is too big.",
    damaged: "the program is damaged.",
    not_found: "the program was not found.",
    no_memory: "there is no memory left. Close another program.",
    disk_error: "the disk cannot be read.",
    other_error: "error {}.",
};

static SPANISH: Texts = Texts {
    home_title: "No hay ningún programa abierto",
    home_help: "Haz clic en + para ver los programas, o pulsa del 1 al 9 para abrir uno.",
    tab_hint: "Tab: pestaña siguiente",
    no_programs: "No hay programas",
    open: "abierto",
    more: "Más programas",
    unavailable: "no disponible",

    power_off: "Apagar",
    suspend: "Suspender",
    settings: "Configuración",
    power_off_now: "¿Apagar ahora?",
    yes: "Sí",
    no: "No",

    section_ssh: "Servidor SSH",
    section_drivers: "Drivers",
    section_logs: "Registro",
    section_language: "Idioma",
    ssh_switch: "Habilitar",
    ssh_running: "En marcha, en el puerto 22",
    ssh_stopped: "Detenido hasta el próximo arranque",
    ssh_unavailable: "Este sistema ha arrancado sin servidor SSH",
    fetch_key: "Traer clave pública",
    fetch_note: "Disponible cuando la cuenta tenga clave",
    log_switch: "Mostrar registro en tiempo real",
    no_log: "Sin líneas todavía",
    log_off: "El registro está desactivado",
    no_devices: "No hay dispositivos",
    devices_error: "No se pueden leer los dispositivos (error {})",
    device_states: ["detectado", "cargado", "funciona", "sin driver"],

    steps_title: "Qué está haciendo el sistema",
    retry: "Reintentar",

    ask_folder: "¿Permitir a {} acceder a {}?",
    allow_once: "Permitir una vez",
    allow_always: "Permitir siempre",
    always_note: "Permitir siempre: pendiente del registro de configuración",
    documents: "Documentos",
    downloads: "Descargas",

    opening: "Abriendo {}…",
    slow: "{} no responde…",
    crashed: "{} ha fallado y se ha cerrado.",
    ended: "{} se ha cerrado.",
    silent: "{} no respondía y se ha cerrado.",
    not_yet: "{}: no disponible todavía.",
    cannot_power_off: "No se puede apagar el equipo (error {}).",
    cannot_switch_ssh: "No se puede cambiar el servidor SSH (error {}).",
    cannot_save_language: "No se puede guardar el idioma (error {}).",
    no_menu: "No se puede mostrar la lista de programas (error {}).",
    no_room_for_settings: "No se puede abrir Configuración: hay demasiadas pestañas abiertas. Cierra una.",
    retrying: "Reintentando…",
    cannot_retry: "No se puede reintentar ahora",
    refused: "No se puede abrir {}: {}",
    too_many: "hay demasiados programas abiertos. Cierra uno.",
    too_big: "el programa es demasiado grande.",
    damaged: "el programa está dañado.",
    not_found: "no se encuentra el programa.",
    no_memory: "no queda memoria. Cierra otro programa.",
    disk_error: "el disco no se puede leer.",
    other_error: "error {}.",
};

static FRENCH: Texts = Texts {
    home_title: "Aucun programme n'est ouvert",
    home_help: "Cliquez sur + pour voir les programmes, ou appuyez sur 1 à 9 pour en ouvrir un.",
    tab_hint: "Tab : onglet suivant",
    no_programs: "Aucun programme",
    open: "ouvert",
    more: "Plus de programmes",
    unavailable: "non disponible",

    power_off: "Éteindre",
    suspend: "Mettre en veille",
    settings: "Paramètres",
    power_off_now: "Éteindre maintenant ?",
    yes: "Oui",
    no: "Non",

    section_ssh: "Serveur SSH",
    section_drivers: "Pilotes",
    section_logs: "Journal",
    section_language: "Langue",
    ssh_switch: "Activer",
    ssh_running: "En marche, sur le port 22",
    ssh_stopped: "Arrêté jusqu'au prochain démarrage",
    ssh_unavailable: "Ce système a démarré sans serveur SSH",
    fetch_key: "Récupérer la clé",
    fetch_note: "Disponible quand le compte aura une clé",
    log_switch: "Afficher le journal en temps réel",
    no_log: "Pas encore de lignes",
    log_off: "Le journal est désactivé",
    no_devices: "Aucun périphérique",
    devices_error: "Impossible de lire les périphériques (erreur {})",
    device_states: ["détecté", "chargé", "fonctionne", "sans pilote"],

    steps_title: "Ce que fait le système",
    retry: "Réessayer",

    ask_folder: "Autoriser {} à utiliser {} ?",
    allow_once: "Autoriser une fois",
    allow_always: "Toujours autoriser",
    always_note: "Toujours autoriser : en attente du registre des paramètres",
    documents: "Documents",
    downloads: "Téléchargements",

    opening: "Ouverture de {}…",
    slow: "{} ne répond pas…",
    crashed: "{} a échoué et a été fermé.",
    ended: "{} s'est fermé.",
    silent: "{} ne répondait pas et a été fermé.",
    not_yet: "{} : pas encore disponible.",
    cannot_power_off: "Impossible d'éteindre l'ordinateur (erreur {}).",
    cannot_switch_ssh: "Impossible de changer le serveur SSH (erreur {}).",
    cannot_save_language: "Impossible d'enregistrer la langue (erreur {}).",
    no_menu: "Impossible d'afficher la liste des programmes (erreur {}).",
    no_room_for_settings: "Impossible d'ouvrir Paramètres : trop d'onglets ouverts. Fermez-en un.",
    retrying: "Nouvel essai…",
    cannot_retry: "Impossible de réessayer maintenant",
    refused: "Impossible d'ouvrir {} : {}",
    too_many: "trop de programmes ouverts. Fermez-en un.",
    too_big: "le programme est trop grand.",
    damaged: "le programme est endommagé.",
    not_found: "le programme est introuvable.",
    no_memory: "mémoire pleine. Fermez un autre programme.",
    disk_error: "le disque est illisible.",
    other_error: "erreur {}.",
};

/// `template` with each `{}` replaced by the next one of `values`.
pub fn fill<const N: usize>(template: &str, values: &[&dyn Display]) -> Text<N> {
    let mut text = Text::new();
    // The end of one that is too long is left out.
    let _ = try_fill(&mut text, template, values);
    text
}

fn try_fill(out: &mut impl Write, template: &str, values: &[&dyn Display]) -> fmt::Result {
    let mut parts = template.split("{}");
    out.write_str(parts.next().unwrap_or(""))?;
    for (value, part) in values.iter().zip(parts) {
        write!(out, "{value}{part}")?;
    }
    Ok(())
}

pub type StepText = Text<160>;

/// What the kernel wrote about a step (`mmpolicy::steps`), its mark or its text,
/// in this language. The kernel writes it in Spanish without accents. What is
/// not in the table stays as it is.
pub fn step(lang: Lang, text: &str) -> StepText {
    let mut out = StepText::new();
    let _ = write_step(&mut out, lang, text);
    out
}

fn write_step(out: &mut StepText, lang: Lang, text: &str) -> fmt::Result {
    let column = match lang {
        Lang::Spanish => return out.write_str(text),
        Lang::English => 1,
        Lang::French => 2,
    };
    let Some((row, values)) = find_step(text) else {
        return out.write_str(text);
    };
    let mut parts = row[column].split("{}");
    out.write_str(parts.next().unwrap_or(""))?;
    for (value, part) in values.into_iter().zip(parts) {
        // Shorter than `text`, so this ends.
        write_step(out, lang, value)?;
        out.write_str(part)?;
    }
    Ok(())
}

/// The row of [`STEPS`] for `text`, and what is in its holes.
fn find_step(text: &str) -> Option<(&'static [&'static str; 3], [&str; 2])> {
    STEPS
        .iter()
        .find_map(|row| Some((row, values(row[0], text)?)))
}

/// What `text` has in the holes of `template`, if it is made from it.
fn values<'a>(template: &str, text: &'a str) -> Option<[&'a str; 2]> {
    let mut values = [""; 2];
    let mut parts = template.split("{}");
    let mut rest = text.strip_prefix(parts.next()?)?;
    for (value, part) in values.iter_mut().zip(parts) {
        let end = if part.is_empty() {
            rest.len()
        } else {
            rest.find(part)?
        };
        *value = &rest[..end];
        rest = &rest[end + part.len()..];
    }
    rest.is_empty().then_some(values)
}

/// The kernel's words, in English and in French. What fills a hole is looked up
/// here too, unless it is a number or a name.
static STEPS: [[&str; 3]; 61] = [
    ["en curso", "running", "en cours"],
    ["listo", "done", "terminé"],
    ["error", "error", "erreur"],
    // The steps.
    [
        "Comprobando la cuenta...",
        "Checking the account...",
        "Vérification du compte...",
    ],
    ["Cuenta verificada", "Account verified", "Compte vérifié"],
    [
        "Enviando la lista de dispositivos sin driver...",
        "Sending the list of devices without a driver...",
        "Envoi de la liste des périphériques sans pilote...",
    ],
    [
        "Lista enviada (1 dispositivo)",
        "List sent (1 device)",
        "Liste envoyée (1 périphérique)",
    ],
    [
        "Lista enviada ({} dispositivos)",
        "List sent ({} devices)",
        "Liste envoyée ({} périphériques)",
    ],
    [
        "El servicio esta preparando 1 driver",
        "The service is preparing 1 driver",
        "Le service prépare 1 pilote",
    ],
    [
        "El servicio esta preparando {} drivers",
        "The service is preparing {} drivers",
        "Le service prépare {} pilotes",
    ],
    [
        "Esperando al servicio, nuevo intento en {} s",
        "Waiting for the service, trying again in {} s",
        "En attente du service, nouvel essai dans {} s",
    ],
    [
        "Descargando el driver de {} (version {})...",
        "Downloading the driver: {} (version {})...",
        "Téléchargement du pilote : {} (version {})...",
    ],
    [
        "Descarga sin terminar: {}. Sigue mas tarde",
        "Download not finished: {}. It goes on later",
        "Téléchargement inachevé : {}. Suite plus tard",
    ],
    [
        "Comprobando la firma...",
        "Checking the signature...",
        "Vérification de la signature...",
    ],
    [
        "Guardado: {} (version {})",
        "Saved: {} (version {})",
        "Enregistré : {} (version {})",
    ],
    [
        "Comprobado, falta tu decision: {} (version {})",
        "Checked, waiting for your decision: {} (version {})",
        "Vérifié, en attente de votre décision : {} (version {})",
    ],
    [
        "Sin guardar: {}, el disco fallo",
        "Not saved: {}, the disk failed",
        "Non enregistré : {}, erreur du disque",
    ],
    ["Rechazado: {}, {}", "Refused: {}, {}", "Refusé : {}, {}"],
    [
        "No habra driver para {}",
        "There will be no driver: {}",
        "Il n'y aura pas de pilote : {}",
    ],
    [
        "Sin iniciar sesion: {}",
        "Not signed in: {}",
        "Non connecté : {}",
    ],
    [
        "Lista sin enviar: {}",
        "List not sent: {}",
        "Liste non envoyée : {}",
    ],
    [
        "Sin respuesta util: {}",
        "No useful answer: {}",
        "Pas de réponse utile : {}",
    ],
    // What a device is.
    ["Disco", "Disk", "Disque"],
    ["Red", "Network", "Réseau"],
    ["Red inalambrica", "Wireless network", "Réseau sans fil"],
    ["Video", "Video", "Vidéo"],
    ["Audio", "Audio", "Audio"],
    ["Otro", "Other", "Autre"],
    // How a request ended.
    [
        "el correo o el codigo no valen",
        "the email or the code is wrong",
        "l'e-mail ou le code est incorrect",
    ],
    [
        "la sesion ya no es valida",
        "the session is no longer valid",
        "la session n'est plus valide",
    ],
    [
        "demasiados intentos, espera {} s",
        "too many attempts, wait {} s",
        "trop d'essais, attendez {} s",
    ],
    [
        "servicio no disponible, espera {} s",
        "service not available, wait {} s",
        "service indisponible, attendez {} s",
    ],
    [
        "no hay tarjeta de red",
        "there is no network card",
        "il n'y a pas de carte réseau",
    ],
    [
        "la red no dio una direccion",
        "the network gave no address",
        "le réseau n'a pas donné d'adresse",
    ],
    [
        "no se encontro el servicio",
        "the service was not found",
        "le service est introuvable",
    ],
    [
        "no hubo conexion segura",
        "there was no secure connection",
        "pas de connexion sécurisée",
    ],
    [
        "no llego la respuesta",
        "the answer did not arrive",
        "la réponse n'est pas arrivée",
    ],
    [
        "la respuesta no sirve",
        "the answer is of no use",
        "la réponse est inutilisable",
    ],
    [
        "el servicio respondio con un error",
        "the service answered with an error",
        "le service a répondu par une erreur",
    ],
    ["cancelado", "cancelled", "annulé"],
    // Why a driver is not used.
    ["sin motivo", "no reason given", "sans motif"],
    [
        "el servicio no lo entrega",
        "the service does not deliver it",
        "le service ne le fournit pas",
    ],
    [
        "este sistema no puede comprobar firmas",
        "this system cannot check signatures",
        "ce système ne peut pas vérifier les signatures",
    ],
    [
        "el disco no tiene sitio para drivers",
        "the disk has no place for drivers",
        "le disque n'a pas de place pour les pilotes",
    ],
    [
        "no queda espacio en el disco",
        "there is no space left on the disk",
        "il n'y a plus d'espace sur le disque",
    ],
    ["el disco fallo", "the disk failed", "erreur du disque"],
    [
        "el tamano no es el anunciado",
        "the size is not the announced one",
        "la taille n'est pas celle annoncée",
    ],
    [
        "falta la lista de drivers retirados",
        "the list of withdrawn drivers is missing",
        "il manque la liste des pilotes retirés",
    ],
    [
        "no es el driver ofrecido",
        "it is not the driver that was offered",
        "ce n'est pas le pilote proposé",
    ],
    [
        "el archivo no es un driver",
        "the file is not a driver",
        "le fichier n'est pas un pilote",
    ],
    [
        "clave de firma desconocida",
        "unknown signing key",
        "clé de signature inconnue",
    ],
    [
        "la firma no es valida",
        "the signature is not valid",
        "la signature n'est pas valide",
    ],
    [
        "es para otra version del sistema",
        "it is for another version of the system",
        "il est pour une autre version du système",
    ],
    [
        "no es para este dispositivo",
        "it is not for this device",
        "il n'est pas pour ce périphérique",
    ],
    ["fue retirado", "it was withdrawn", "il a été retiré"],
    [
        "ya fallo en este equipo",
        "it already failed on this computer",
        "il a déjà échoué sur cet ordinateur",
    ],
    [
        "es mas antiguo que el instalado",
        "it is older than the installed one",
        "il est plus ancien que celui installé",
    ],
    [
        "el archivo esta danado",
        "the file is damaged",
        "le fichier est endommagé",
    ],
    ["FireWire", "FireWire", "FireWire"],
    ["USB", "USB", "USB"],
    ["SMBus", "SMBus", "SMBus"],
];

#[cfg(test)]
mod tests;
