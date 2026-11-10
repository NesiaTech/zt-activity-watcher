// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Minimal internationalisation, checked at compile time: Spanish and English.
//!
//! Each fixed text is a method of [`Tr`] with an exhaustive `match` on [`Lang`]: adding a language
//! forces every text to be translated. Texts with parameters are plain functions.
//!
//! The language of each request is decided as follows: `?lang=` (which also sets a cookie) > `lang` cookie >
//! `Accept-Language` header > server default language (`ZTAW_LANG`, or the system locale).

use crate::{domain::Freshness, groups::GroupError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Es,
    En,
}

pub const SUPPORTED: [Lang; 2] = [Lang::Es, Lang::En];

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Es => "es",
            Lang::En => "en",
        }
    }

    /// Name of the language in its own language.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::Es => "Español",
            Lang::En => "English",
        }
    }

    /// Accepts `es`, `en`, `es-ES`, `en_GB.UTF-8`, `ES`...
    pub fn parse(tag: &str) -> Option<Lang> {
        let primary = tag.trim().split(['-', '_', '.', '@']).next()?.to_ascii_lowercase();
        match primary.as_str() {
            "es" => Some(Lang::Es),
            "en" => Some(Lang::En),
            _ => None,
        }
    }

    /// First supported language of an `Accept-Language` header, honouring the `q` weights.
    pub fn from_accept_language(header: &str) -> Option<Lang> {
        let mut tags: Vec<(f32, usize, &str)> = header
            .split(',')
            .enumerate()
            .filter_map(|(i, part)| {
                let mut it = part.split(';');
                let tag = it.next()?.trim();
                if tag.is_empty() || tag == "*" {
                    return None;
                }
                let q = it
                    .find_map(|p| p.trim().strip_prefix("q=").map(str::to_string))
                    .map(|q| q.trim().parse::<f32>().unwrap_or(0.0))
                    .unwrap_or(1.0);
                (q > 0.0).then_some((q, i, tag))
            })
            .collect();
        tags.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        tags.into_iter().find_map(|(_, _, t)| Lang::parse(t))
    }

    /// System language according to `LC_ALL`, `LC_MESSAGES` and `LANG` (the first one that is set).
    /// `C` and `POSIX` do not indicate any language.
    pub fn from_system_locale(get: impl Fn(&str) -> Option<String>) -> Option<Lang> {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|k| get(k))
            .map(|v| v.trim().to_string())
            .find(|v| !v.is_empty())
            .and_then(|v| Lang::parse(&v))
    }
}

/// Access to the texts in a language. It is `Copy`: it is passed to the templates by value.
#[derive(Debug, Clone, Copy)]
pub struct Tr(pub Lang);

macro_rules! strings {
    ($($name:ident: $es:literal, $en:literal;)*) => {
        impl Tr {
            $(pub fn $name(self) -> &'static str {
                match self.0 { Lang::Es => $es, Lang::En => $en }
            })*
        }
    };
}

strings! {
    // General structure
    nav_label: "Vistas", "Views";
    nav_table: "Tabla", "Table";
    nav_graph: "Grafo", "Graph";
    language: "Idioma", "Language";
    page_nodes: "Nodos", "Nodes";
    na: "n/d", "n/a";
    no_data: "sin dato", "no data";
    no_group: "Sin grupo", "No group";
    no_name: "sin nombre", "unnamed";
    yes: "sí", "yes";
    no: "no", "no";
    // Table
    h1_nodes: "Nodos de la red", "Network nodes";
    threshold_label: "Umbral de antigüedad", "“Last seen” threshold";
    threshold_hint: "Un número con unidad s, m, h o d, por ejemplo 30m, 2h o 1d (sin unidad son segundos)", "A number with unit s, m, h or d, for example 30m, 2h or 1d (without a unit it is seconds)";
    apply: "Aplicar", "Apply";
    shortcuts: "Atajos:", "Shortcuts:";
    note_seen_pre: "«Visto por última vez» se calcula con", "“Last seen” is calculated from";
    note_seen_post: ": la última vez que un controlador de ZeroTier vio al nodo. No significa que esté conectado ahora. Verde, ámbar y rojo indican dentro del umbral, hasta el triple y más allá.",
        ": the last time a ZeroTier controller saw the node. It does not mean the node is connected right now. Green, amber and red mean within the threshold, up to three times it, and beyond.";
    label_central: "Central", "Central";
    label_local: "zerotier-one local", "Local zerotier-one";
    refresh_running: "La tabla se actualiza sola cada 30 s.", "The table updates itself every 30 s.";
    refresh_paused: "Actualización automática en pausa.", "Automatic updates are paused.";
    pause_refresh: "Pausar la actualización automática", "Pause automatic updates";
    resume_refresh: "Reanudar la actualización automática", "Resume automatic updates";
    caption_nodes: "Nodos de la red y cuándo fueron vistos por última vez", "Network nodes and when they were last seen";
    col_name: "Nombre", "Name";
    col_id: "ID de nodo", "Node ID";
    col_ips: "IPs asignadas", "Assigned IPs";
    col_status: "Autorización", "Authorization";
    col_version: "Versión", "Version";
    col_seen: "Visto por última vez (controlador)", "Last seen (controller)";
    col_local: "Visto por este nodo", "Seen by this node";
    col_group: "Grupo", "Group";
    no_nodes_yet: "Aún no hay nodos. Esperando la primera consulta a Central.", "No nodes yet. Waiting for the first query to Central.";
    // Authorization state
    status_authorized: "autorizado", "authorized";
    status_not_authorized: "no autorizado", "not authorized";
    status_rejected: "rechazado", "rejected";
    status_unknown: "desconocido", "unknown";
    // Query state
    st_never: "aún sin consultar", "not queried yet";
    st_local_none: "no disponible (n/d)", "unavailable (n/a)";
    st_local_disabled: "desactivado en esta ejecución (ZTAW_LOCAL_ENABLED=false)", "disabled in this run (ZTAW_LOCAL_ENABLED=false)";
    local_disabled: "desactivado", "disabled";
    // Node detail
    back_to_table: "← Volver a la tabla", "← Back to the table";
    node_absent: "Este nodo ya no aparece en la última consulta a Central.", "This node no longer appears in the latest query to Central.";
    dt_status: "Autorización", "Authorization";
    dt_ips: "IPs asignadas", "Assigned IPs";
    dt_agent: "Versión del agente", "Agent version";
    dt_system: "Sistema", "System";
    dt_last_ip: "Última IP vista", "Last IP seen";
    dt_seen_controller: "Visto por última vez (controlador)", "Last seen (controller)";
    dt_seen_local: "Visto por este nodo", "Seen by this node";
    threshold_word: "umbral", "threshold";
    availability_h: "Disponibilidad según las consultas", "Availability according to the queries";
    col_window: "Ventana", "Window";
    col_within_threshold: "Dentro del umbral", "Within the threshold";
    col_queries: "Consultas", "Queries";
    window_24h: "Últimas 24 h", "Last 24 h";
    window_7d: "Últimos 7 d", "Last 7 d";
    availability_note_pre: "Es el porcentaje de consultas a Central en las que", "It is the percentage of queries to Central in which";
    availability_note_post: " estaba dentro del umbral, no de tiempo conectado. Solo cuenta las consultas que esta app ha hecho.",
        " was within the threshold, not of connected time. It only counts the queries this app has made.";
    recent_obs_h: "Últimas observaciones", "Latest observations";
    col_query: "Consulta", "Query";
    col_source: "Fuente", "Source";
    col_seen_lst: "Visto (lastSeenTime)", "Seen (lastSeenTime)";
    col_last_ip: "Última IP", "Last IP";
    no_obs: "Todavía no hay observaciones.", "There are no observations yet.";
    source_central: "Central", "Central";
    source_local: "zerotier-one local", "Local zerotier-one";
    // Graph
    h1_graph: "Grafo de nodos por grupo", "Graph of nodes by group";
    groups_h: "Grupos", "Groups";
    new_group: "Nuevo grupo", "New group";
    name_placeholder: "Nombre", "Name";
    new_group_color: "Color del nuevo grupo", "New group color";
    create: "Crear", "Create";
    no_groups_yet: "Aún no hay grupos. Crea uno y asigna nodos desde la tabla.", "There are no groups yet. Create one and assign nodes from the table.";
    save: "Guardar", "Save";
    delete: "Borrar", "Delete";
    hide_edges: "Ocultar conexiones", "Hide edges";
    show_edges: "Mostrar conexiones", "Show edges";
    edges_hidden: "Conexiones ocultas.", "Edges hidden.";
    edges_note_local_unavailable: "Conexiones no disponibles: no hay datos recientes del zerotier-one local (su estado está arriba).", "Edges unavailable: there is no recent data from the local zerotier-one (its status is shown above).";
    edges_note_local_disabled: "Conexiones desactivadas: la consulta al zerotier-one local está desactivada.", "Edges disabled: querying the local zerotier-one is turned off.";
    edges_note_not_member: "Conexiones no disponibles: el nodo local no es miembro de esta red.", "Edges unavailable: the local node is not a member of this network.";
    legend_label: "Leyenda", "Legend";
    legend_stale: "Pasado el umbral, hasta el triple", "Past the threshold, up to three times";
    legend_old: "Más allá del triple", "Beyond three times";
    legend_unknown: "Sin dato", "No data";
    legend_direct: "Ruta directa desde el nodo local", "Direct path from the local node";
    legend_relay: "Sin ruta directa (relay)", "No direct path (relay)";
    legend_local: "Nodo local", "Local node";
    graph_note_pre: "El color y la forma de cada nodo salen de", "The color and shape of each node come from";
    graph_note_mid: ": la última vez que un controlador de ZeroTier vio al nodo, no que esté conectado ahora. Para asignar nodos a grupos usa el selector de la ",
        ": the last time a ZeroTier controller saw the node, not that it is connected now. To assign nodes to groups use the selector in the ";
    graph_note_table: "tabla", "table";
    svg_title: "Grafo de nodos agrupados", "Graph of grouped nodes";
    flash_error: "No se pudo completar la operación.", "The operation could not be completed.";
    flash_offline: "No se pudo contactar con el servidor.", "Could not reach the server.";
    group_autosave: "Al elegir un grupo en la tabla, se guarda solo tras un instante.", "Choosing a group in the table saves it automatically after a moment.";
    graph_region: "Grafo (se desplaza en horizontal si no cabe)", "Graph (scrolls sideways if it does not fit)";
    nodes_region: "Tabla de nodos (se desplaza en horizontal si no cabe)", "Table of nodes (scrolls sideways if it does not fit)";
    availability_region: "Disponibilidad (se desplaza en horizontal si no cabe)", "Availability (scrolls sideways if it does not fit)";
    observations_region: "Últimas observaciones (se desplaza en horizontal si no cabe)", "Latest observations (scrolls sideways if it does not fit)";
    svg_empty_group: "sin nodos", "no nodes";
    svg_empty: "No hay nodos ni grupos que dibujar.", "There are no nodes or groups to draw.";
    // Information card
    tip_status: "Autorización", "Authorization";
    tip_seen_ctrl: "Visto (controlador)", "Seen (controller)";
    tip_seen_local: "Visto por este nodo", "Seen by this node";
    tip_route: "Ruta desde el nodo local", "Route from the local node";
    tip_ips: "IPs", "IPs";
    tip_version: "Versión", "Version";
    tip_group: "Grupo", "Group";
    route_is_local: "este es el nodo local", "this is the local node";
    route_none: "sin ruta directa", "no direct path";
    // License
    license: "Licencia", "License";
    credit_made_in: "Hecho en el Atlántico por ", "Made in the Atlantic by ";
    license_intro: "Este programa se distribuye bajo cualquiera de las dos licencias siguientes, a tu elección.", "This program is distributed under either of the following licenses, at your option.";
    third_party: "Código de terceros", "Third-party code";
    license_htmx: "HTMX 2.0.4, incluido en el binario, se distribuye con la licencia Zero-Clause BSD.", "HTMX 2.0.4, bundled in the binary, is distributed under the Zero-Clause BSD license.";
    // Errors and loose responses
    err_name: "El nombre del grupo debe tener entre 1 y 40 caracteres, sin caracteres de control", "The group name must be 1 to 40 characters, with no control characters";
    err_color: "El color no pertenece a la paleta", "The color is not in the palette";
    err_too_many_groups: "No se pueden crear más grupos: el máximo es 50", "No more groups can be created: the maximum is 50";
    err_group_not_found: "grupo no encontrado", "group not found";
    err_group_gone: "Ese grupo ya no existe (quizá se borró en otra pestaña). La lista de grupos se ha actualizado.",
        "That group no longer exists (it may have been deleted in another tab). The list of groups has been updated.";
    err_node_not_found: "nodo no encontrado", "node not found";
    err_group_invalid: "grupo no válido", "invalid group";
    err_origin: "origen no permitido", "origin not allowed";
    err_host: "host no permitido", "host not allowed";
    err_cross_site: "petición desde otro sitio no permitida", "cross-site request not allowed";
    err_internal: "error interno", "internal error";
}

impl Tr {
    pub fn code(self) -> &'static str {
        self.0.code()
    }

    /// SPDX expression of the program's license (from `Cargo.toml`).
    pub fn license_id(self) -> &'static str {
        env!("CARGO_PKG_LICENSE")
    }

    pub fn native_name(self) -> &'static str {
        self.0.native_name()
    }

    pub fn status(self, s: Option<&str>) -> &'static str {
        match s {
            Some("authorized") => self.status_authorized(),
            Some("not_authorized") => self.status_not_authorized(),
            Some("rejected") => self.status_rejected(),
            _ => self.status_unknown(),
        }
    }

    pub fn freshness(self, f: Freshness) -> &'static str {
        match (f, self.0) {
            (Freshness::Within, Lang::Es) => "dentro del umbral",
            (Freshness::Within, Lang::En) => "within the threshold",
            (Freshness::Stale, Lang::Es) => "pasado el umbral (hasta el triple)",
            (Freshness::Stale, Lang::En) => "past the threshold (up to three times)",
            (Freshness::Old, Lang::Es) => "más allá del triple del umbral",
            (Freshness::Old, Lang::En) => "beyond three times the threshold",
            (Freshness::Unknown, _) => self.no_data(),
        }
    }

    pub fn color_name(self, key: &str) -> &'static str {
        match (key, self.0) {
            ("blue", Lang::Es) => "Azul",
            ("blue", Lang::En) => "Blue",
            ("violet", Lang::Es) => "Violeta",
            ("violet", Lang::En) => "Violet",
            ("pink", Lang::Es) => "Rosa",
            ("pink", Lang::En) => "Pink",
            ("orange", Lang::Es) => "Naranja",
            ("orange", Lang::En) => "Orange",
            ("teal", Lang::Es) => "Turquesa",
            ("teal", Lang::En) => "Teal",
            ("brown", Lang::Es) => "Marrón",
            ("brown", Lang::En) => "Brown",
            ("lime", Lang::Es) => "Lima",
            ("lime", Lang::En) => "Lime",
            ("gray", Lang::Es) | (_, Lang::Es) => "Gris",
            ("gray", Lang::En) | (_, Lang::En) => "Gray",
        }
    }

    pub fn group_error(self, e: &GroupError) -> &'static str {
        match e {
            GroupError::InvalidName => self.err_name(),
            GroupError::InvalidColor => self.err_color(),
            GroupError::TooMany => self.err_too_many_groups(),
            GroupError::NotFound => self.err_group_not_found(),
            GroupError::Db(_) => self.err_internal(),
        }
    }

    /// "hace 5 min" / "5 min ago".
    pub fn ago(self, age_secs: i64) -> String {
        let age = age_secs.max(0);
        let (d, h, m) = (age / 86_400, (age % 86_400) / 3600, (age % 3600) / 60);
        match self.0 {
            Lang::Es => {
                if age < 60 {
                    "hace unos segundos".to_string()
                } else if age < 3600 {
                    format!("hace {m} min")
                } else if age < 86_400 {
                    if m == 0 { format!("hace {h} h") } else { format!("hace {h} h {m} min") }
                } else if h == 0 {
                    format!("hace {d} d")
                } else {
                    format!("hace {d} d {h} h")
                }
            }
            Lang::En => {
                if age < 60 {
                    "just now".to_string()
                } else if age < 3600 {
                    format!("{m} min ago")
                } else if age < 86_400 {
                    if m == 0 { format!("{h} h ago") } else { format!("{h} h {m} min ago") }
                } else if h == 0 {
                    format!("{d} d ago")
                } else {
                    format!("{d} d {h} h ago")
                }
            }
        }
    }

    /// "X ago" or "no data", in the language.
    pub fn ago_text(self, seen: Option<i64>, now: i64) -> String {
        match seen {
            Some(t) => self.ago(now - t),
            None => self.no_data().to_string(),
        }
    }

    pub fn n_nodes(self, n: usize) -> String {
        match (self.0, n) {
            (Lang::Es, 1) => "1 nodo".to_string(),
            (Lang::Es, n) => format!("{n} nodos"),
            (Lang::En, 1) => "1 node".to_string(),
            (Lang::En, n) => format!("{n} nodes"),
        }
    }

    pub fn n_of_m(self, a: i64, b: i64) -> String {
        match self.0 {
            Lang::Es => format!("{a} de {b}"),
            Lang::En => format!("{a} of {b}"),
        }
    }

    /// Percentage with the decimal separator of the language (and, in Spanish, a non-breaking space before `%`).
    pub fn pct(self, within: i64, total: i64) -> String {
        if total == 0 {
            return self.no_data().to_string();
        }
        let v = format!("{:.1}", within as f64 * 100.0 / total as f64);
        match self.0 {
            Lang::Es => format!("{}\u{a0}%", v.replace('.', ",")),
            Lang::En => format!("{v}%"),
        }
    }

    pub fn st_ok(self, ago: &str) -> String {
        match self.0 {
            Lang::Es => format!("última consulta correcta {ago}"),
            Lang::En => format!("last successful query {ago}"),
        }
    }

    pub fn st_failed(self, err: &str, ago: &str) -> String {
        match self.0 {
            Lang::Es => format!("última consulta fallida ({err}); último dato correcto: {ago}"),
            Lang::En => format!("last query failed ({err}); last good data: {ago}"),
        }
    }

    pub fn st_stalled(self, ago: &str) -> String {
        match self.0 {
            Lang::Es => format!("detenido: última consulta {ago}"),
            Lang::En => format!("stalled: last query {ago}"),
        }
    }

    pub fn st_local_err(self, err: &str) -> String {
        match self.0 {
            Lang::Es => format!("no disponible: {err}"),
            Lang::En => format!("unavailable: {err}"),
        }
    }

    /// Translates the error code stored by the pollers. An unknown code is shown as is.
    pub fn poll_error(self, code: &str) -> String {
        let es = self.0 == Lang::Es;
        match code {
            "timeout" => if es { "tiempo de espera agotado" } else { "timed out" }.to_string(),
            "connect" => if es { "no se pudo conectar" } else { "could not connect" }.to_string(),
            "http" => if es { "error HTTP" } else { "HTTP error" }.to_string(),
            "decode" => if es { "respuesta no interpretable" } else { "unreadable response" }.to_string(),
            "guard" => if es { "petición rechazada por el cliente de solo lectura" } else { "request rejected by the read-only client" }
                .to_string(),
            "db" => if es { "error de base de datos" } else { "database error" }.to_string(),
            "unauthorized_local" => {
                if es { "el servicio rechazó el token local" } else { "the service rejected the local token" }.to_string()
            }
            "too_large" => if es { "respuesta demasiado grande" } else { "response too large" }.to_string(),
            "invalid_url" => if es { "URL base no válida" } else { "invalid base URL" }.to_string(),
            "token_empty" => if es { "el fichero del token local está vacío" } else { "the local token file is empty" }.to_string(),
            "token_not_a_file" => if es {
                "la ruta del token local no es un fichero regular: indica el fichero del token en ZTAW_LOCAL_AUTHTOKEN_FILE"
            } else {
                "the local token path is not a regular file: set ZTAW_LOCAL_AUTHTOKEN_FILE to the token file"
            }
            .to_string(),
            c => {
                if let Some(code) = c.strip_prefix("status:") {
                    if es { format!("respuesta con estado {code}") } else { format!("response with status {code}") }
                } else if let Some(kind) = c.strip_prefix("token_unreadable:") {
                    // `kind` is the `std::io::ErrorKind` of the read; the two usual ones get a way out.
                    match kind {
                        "PermissionDenied" => if es {
                            "sin permiso para leer el fichero del token local: usa ZTAW_LOCAL_AUTHTOKEN, o ZTAW_LOCAL_ENABLED=false para no consultarlo"
                        } else {
                            "no permission to read the local token file: set ZTAW_LOCAL_AUTHTOKEN, or ZTAW_LOCAL_ENABLED=false to stop querying it"
                        }
                        .to_string(),
                        "NotFound" => if es {
                            "no existe el fichero del token local: ¿está instalado zerotier-one? Su ruta se puede indicar con ZTAW_LOCAL_AUTHTOKEN_FILE"
                        } else {
                            "the local token file does not exist: is zerotier-one installed? Its path can be set with ZTAW_LOCAL_AUTHTOKEN_FILE"
                        }
                        .to_string(),
                        _ => if es { format!("no se pudo leer el token local ({kind})") } else { format!("could not read the local token ({kind})") },
                    }
                } else {
                    c.to_string()
                }
            }
        }
    }

    pub fn group_summary(self, color_name: &str, n: usize) -> String {
        format!("({color_name}, {})", self.n_nodes(n))
    }

    pub fn aria_group_of(self, name: &str) -> String {
        match self.0 {
            Lang::Es => format!("Grupo de {name}"),
            Lang::En => format!("Group for {name}"),
        }
    }

    pub fn aria_node_link(self, id: &str, name: &str) -> String {
        match self.0 {
            Lang::Es => format!("{id}, detalle de {name}"),
            Lang::En => format!("{id}, details of {name}"),
        }
    }

    pub fn aria_group_name(self, g: &str) -> String {
        match self.0 {
            Lang::Es => format!("Nombre del grupo {g}"),
            Lang::En => format!("Name of group {g}"),
        }
    }

    pub fn aria_group_color(self, g: &str) -> String {
        match self.0 {
            Lang::Es => format!("Color del grupo {g}"),
            Lang::En => format!("Color of group {g}"),
        }
    }

    pub fn aria_move_up(self, g: &str) -> String {
        match self.0 {
            Lang::Es => format!("Subir {g}"),
            Lang::En => format!("Move {g} up"),
        }
    }

    pub fn aria_move_down(self, g: &str) -> String {
        match self.0 {
            Lang::Es => format!("Bajar {g}"),
            Lang::En => format!("Move {g} down"),
        }
    }

    pub fn aria_delete(self, g: &str) -> String {
        match self.0 {
            Lang::Es => format!("Borrar {g}"),
            Lang::En => format!("Delete {g}"),
        }
    }

    pub fn confirm_delete(self, g: &str) -> String {
        match self.0 {
            Lang::Es => format!("¿Borrar el grupo «{g}»? Sus nodos pasarán a «sin grupo»."),
            Lang::En => format!("Delete group “{g}”? Its nodes will become “no group”."),
        }
    }

    pub fn notice_group_created(self, g: &str) -> String {
        match self.0 {
            Lang::Es => format!("Grupo «{g}» creado."),
            Lang::En => format!("Group “{g}” created."),
        }
    }

    pub fn notice_group_saved(self, g: &str) -> String {
        match self.0 {
            Lang::Es => format!("Grupo «{g}» guardado."),
            Lang::En => format!("Group “{g}” saved."),
        }
    }

    pub fn notice_group_moved(self, g: &str, pos: usize, total: usize) -> String {
        match self.0 {
            Lang::Es => format!("«{g}» está ahora en la posición {pos} de {total}."),
            Lang::En => format!("“{g}” is now in position {pos} of {total}."),
        }
    }

    pub fn notice_group_deleted(self, g: &str) -> String {
        match self.0 {
            Lang::Es => format!("Grupo «{g}» borrado; sus nodos quedan sin grupo."),
            Lang::En => format!("Group “{g}” deleted; its nodes have no group now."),
        }
    }

    pub fn notice_node_grouped(self, node: &str, group: Option<&str>) -> String {
        match (self.0, group) {
            (Lang::Es, Some(g)) => format!("«{node}» asignado al grupo «{g}»."),
            (Lang::Es, None) => format!("«{node}» queda sin grupo."),
            (Lang::En, Some(g)) => format!("“{node}” assigned to group “{g}”."),
            (Lang::En, None) => format!("“{node}” now has no group."),
        }
    }

    pub fn edges_drawn(self, n: usize) -> String {
        match (self.0, n) {
            (Lang::Es, 1) => "1 conexión desde el nodo local.".to_string(),
            (Lang::Es, n) => format!("{n} conexiones desde el nodo local."),
            (Lang::En, 1) => "1 edge from the local node.".to_string(),
            (Lang::En, n) => format!("{n} edges from the local node."),
        }
    }

    pub fn legend_within(self, max: &str) -> String {
        match self.0 {
            Lang::Es => format!("Dentro del umbral (≤ {max})"),
            Lang::En => format!("Within the threshold (≤ {max})"),
        }
    }

    pub fn route_direct(self, ms: Option<i64>) -> String {
        match (self.0, ms) {
            (Lang::Es, Some(ms)) => format!("directa · {ms} ms"),
            (Lang::Es, None) => "directa".to_string(),
            (Lang::En, Some(ms)) => format!("direct · {ms} ms"),
            (Lang::En, None) => "direct".to_string(),
        }
    }

    pub fn ips_more(self, first: &str, more: usize) -> String {
        match self.0 {
            Lang::Es => format!("{first} (+{more} más)"),
            Lang::En => format!("{first} (+{more} more)"),
        }
    }

    pub fn graph_summary(self, nodes: usize, groups: usize, ungrouped: usize, max: &str) -> String {
        match self.0 {
            Lang::Es => format!(
                "{nodes} nodos en {groups} grupos y {ungrouped} sin grupo. Cada nodo es un marcador con su nombre y cuándo fue visto por última vez; el umbral es {max}."
            ),
            Lang::En => format!(
                "{nodes} nodes in {groups} groups and {ungrouped} without a group. Each node is a marker with its name and when it was last seen; the threshold is {max}."
            ),
        }
    }

    pub fn graph_summary_edges(self, n: usize) -> String {
        match self.0 {
            Lang::Es => format!(
                " Se dibujan {n} conexiones desde el nodo local: línea continua para ruta directa y discontinua para sin ruta directa."
            ),
            Lang::En => {
                format!(" {n} edges from the local node are drawn: solid line for a direct path and dashed line for no direct path.")
            }
        }
    }

    pub fn graph_summary_group(self, name: &str, n: usize) -> String {
        format!(" {name}: {n}.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_languages() {
        assert_eq!(Lang::parse("es"), Some(Lang::Es));
        assert_eq!(Lang::parse("ES-es"), Some(Lang::Es));
        assert_eq!(Lang::parse("en_GB.UTF-8"), Some(Lang::En));
        assert_eq!(Lang::parse("fr"), None);
        assert_eq!(Lang::parse(""), None);
    }

    #[test]
    fn accept_language_respects_weights_and_order() {
        let al = Lang::from_accept_language;
        assert_eq!(al("es-ES,es;q=0.9,en;q=0.8"), Some(Lang::Es));
        assert_eq!(al("en-US,en;q=0.9,es;q=0.8"), Some(Lang::En));
        assert_eq!(al("fr-FR,fr;q=0.9,en;q=0.5"), Some(Lang::En));
        assert_eq!(al("en;q=0.3, es;q=0.7"), Some(Lang::Es));
        assert_eq!(al("fr, de;q=0.8"), None);
        assert_eq!(al("*"), None);
        assert_eq!(al("es;q=0, en;q=0.1"), Some(Lang::En), "q=0 means not acceptable");
        assert_eq!(al(""), None);
        assert_eq!(al("es;q=garbage, en"), Some(Lang::En), "an unreadable weight is the same as 0");
    }

    #[test]
    fn system_language() {
        let env =
            |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
        assert_eq!(Lang::from_system_locale(env(&[("LANG", "es_ES.UTF-8")])), Some(Lang::Es));
        assert_eq!(Lang::from_system_locale(env(&[("LANG", "es_ES.UTF-8"), ("LC_ALL", "en_US.UTF-8")])), Some(Lang::En));
        assert_eq!(Lang::from_system_locale(env(&[("LANG", "C")])), None);
        assert_eq!(Lang::from_system_locale(env(&[("LANG", "POSIX")])), None);
        assert_eq!(Lang::from_system_locale(env(&[("LC_ALL", ""), ("LANG", "en_GB")])), Some(Lang::En));
        assert_eq!(Lang::from_system_locale(env(&[])), None);
    }

    #[test]
    fn ago_text_in_both_languages() {
        let (es, en) = (Tr(Lang::Es), Tr(Lang::En));
        assert_eq!(es.ago(5), "hace unos segundos");
        assert_eq!(en.ago(5), "just now");
        assert_eq!(es.ago(300), "hace 5 min");
        assert_eq!(en.ago(300), "5 min ago");
        assert_eq!(es.ago(2 * 3600 + 300), "hace 2 h 5 min");
        assert_eq!(en.ago(2 * 3600 + 300), "2 h 5 min ago");
        assert_eq!(es.ago(3 * 86_400 + 7200), "hace 3 d 2 h");
        assert_eq!(en.ago(3 * 86_400), "3 d ago");
        assert_eq!(es.ago(-30), "hace unos segundos");
        assert_eq!(es.ago_text(None, 100), "sin dato");
        assert_eq!(en.ago_text(None, 100), "no data");
    }

    #[test]
    fn plurals_and_percentages() {
        assert_eq!(Tr(Lang::Es).n_nodes(1), "1 nodo");
        assert_eq!(Tr(Lang::Es).n_nodes(3), "3 nodos");
        assert_eq!(Tr(Lang::En).n_nodes(1), "1 node");
        assert_eq!(Tr(Lang::En).edges_drawn(1), "1 edge from the local node.");
        assert_eq!(Tr(Lang::Es).pct(1, 3), "33,3\u{a0}%", "a non-breaking space before %");
        assert_eq!(Tr(Lang::En).pct(1, 3), "33.3%");
        assert_eq!(Tr(Lang::Es).pct(0, 0), "sin dato");
    }

    #[test]
    fn poll_errors_are_translated_and_unknown_ones_pass_through() {
        let (es, en) = (Tr(Lang::Es), Tr(Lang::En));
        assert_eq!(es.poll_error("connect"), "no se pudo conectar");
        assert_eq!(en.poll_error("connect"), "could not connect");
        assert_eq!(en.poll_error("status:401"), "response with status 401");
        assert_eq!(es.poll_error("token_unreadable:IsADirectory"), "no se pudo leer el token local (IsADirectory)");
        assert_eq!(en.poll_error("token_unreadable:IsADirectory"), "could not read the local token (IsADirectory)");
        assert_eq!(en.poll_error("unauthorized_local"), "the service rejected the local token");
        assert_eq!(es.poll_error("too_large"), "respuesta demasiado grande");
        assert_eq!(en.poll_error("too_large"), "response too large");
        assert_eq!(es.poll_error("invalid_url"), "URL base no válida");
        assert_eq!(en.poll_error("invalid_url"), "invalid base URL");
        assert_eq!(es.poll_error("some old stored text"), "some old stored text");
    }

    #[test]
    fn the_usual_local_token_errors_say_what_to_do() {
        for lang in SUPPORTED {
            let tr = Tr(lang);
            let denied = tr.poll_error("token_unreadable:PermissionDenied");
            assert!(denied.contains("ZTAW_LOCAL_AUTHTOKEN,") && denied.contains("ZTAW_LOCAL_ENABLED=false"), "{denied}");
            let missing = tr.poll_error("token_unreadable:NotFound");
            assert!(missing.contains("zerotier-one") && missing.contains("ZTAW_LOCAL_AUTHTOKEN_FILE"), "{missing}");
            for text in [&denied, &missing] {
                assert!(!text.contains("PermissionDenied") && !text.contains("NotFound"), "no Rust error names: {text}");
            }
        }
        for lang in SUPPORTED {
            let not_a_file = Tr(lang).poll_error("token_not_a_file");
            assert!(not_a_file.contains("ZTAW_LOCAL_AUTHTOKEN_FILE") && !not_a_file.contains("token_not_a_file"), "{not_a_file}");
        }
        assert!(Tr(Lang::Es).poll_error("token_not_a_file").starts_with("la ruta del token local no es un fichero regular"));
        assert!(Tr(Lang::En).poll_error("token_not_a_file").starts_with("the local token path is not a regular file"));
        assert!(Tr(Lang::Es).poll_error("token_unreadable:PermissionDenied").starts_with("sin permiso"));
        assert!(Tr(Lang::En).poll_error("token_unreadable:NotFound").starts_with("the local token file does not exist"));
    }

    #[test]
    fn the_group_limit_message_quotes_the_limit() {
        for lang in SUPPORTED {
            assert!(Tr(lang).group_error(&GroupError::TooMany).contains(&crate::groups::MAX_GROUPS.to_string()));
        }
    }

    #[test]
    fn every_freshness_and_color_has_text() {
        for lang in SUPPORTED {
            let tr = Tr(lang);
            for f in [Freshness::Within, Freshness::Stale, Freshness::Old, Freshness::Unknown] {
                assert!(!tr.freshness(f).is_empty());
            }
        }
        for (key, _) in crate::groups::PALETTE {
            assert_ne!(Tr(Lang::Es).color_name(key), Tr(Lang::En).color_name(key), "the color {key} is not translated");
        }
    }
}
