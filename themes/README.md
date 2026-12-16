# Creator Themes — GitViewerRust

Esta carpeta contiene **temas de ejemplo** en formato `.json` (y sirve como guía para crear o compartir tus propios temas).

---

## Cómo cargar o crear un tema

1. Abre **Configuración → Interfaz (`Apariencia`)** dentro de la app.
2. Usa los botones junto al selector de **Tema**:
   - **`Exportar plantilla`**: genera un archivo `.json` completo con todos los colores disponibles del tema seleccionado.
   - **`Importar .json`**: valida e instala cualquier `.json` en tu carpeta de temas.
   - **`Carpeta`**: abre la carpeta de temas del sistema:
     - **Windows:** `%APPDATA%\git_diff_ui\themes\`
     - **macOS:** `~/Library/Application Support/git_diff_ui/themes/`
     - **Linux:** `~/.config/git_diff_ui/themes/`
   - **`Recargar`**: vuelve a leer los archivos `.json` al instante mientras editas tu tema.

---

## Herencia parcial (crea un tema en 6 líneas)

No necesitas definir los ~70 colores: cualquier color omitido en `"colors"` hereda automáticamente de `"base"` (`"dark"` o `"light"`).

```json
{
  "name": "Mi Tema Rápido",
  "author": "Tu Nombre",
  "base": "dark",
  "colors": {
    "panel_bg": "#16161e",
    "window_bg": "#1a1b26",
    "card_bg": "#1f2335",
    "canvas_bg": "#16161e",
    "text": "#c0caf5",
    "accent": "#7aa2f7"
  }
}
```

Formatos hex soportados: `#RGB`, `#RRGGBB`, `#RRGGBBAA`.

---

## Claves disponibles en `"colors"`

### Atajos rápidos (aplican en cascada primero)
| Clave | Qué colorea por defecto |
| --- | --- |
| `panel_bg` | Fondo de barra lateral, paneles y barra de título (`chrome_caption`) |
| `window_bg` | Fondo de ventanas modales |
| `extreme_bg` | Fondo de inputs y cuadros de código |
| `card_bg` | Tarjetas principales y de diff (`card_bg`, `diff_card_bg`) |
| `canvas_bg` / `surface_bg` | Fondo del **Grafo de ramas** y del **Visor de archivos** |
| `text` | Texto principal, barra de título (`chrome_text`), `diff_ctx_fg`, `ref_fg` |
| `accent` | `accent_blue`, bordes seleccionados (`card_selected_border`) y selección |
| `border` | Bordes de tarjeta (`card_border`), divisores (`divider`) y borde de ventana |

### Claves granulares (sobrescriben los atajos si se especifican)
- **Ventana y Visuals:** `panel_fill`, `window_fill`, `extreme_bg`, `text_primary`, `selection_bg`, `chrome_caption`, `chrome_text`, `chrome_border`
- **Superficies y UI:** `card_bg`, `card_selected_bg`, `card_header_bg`, `card_border`, `card_selected_border`, `diff_card_bg`, `canvas_bg`, `sub_box_bg`, `text_muted`, `accent_blue`, `line_num_fg`, `divider`
- **Badges y estados:** `badge_local_bg`, `badge_local_fg`, `staged_badge_bg`, `staged_badge_fg`, `ref_remote_bg`, `ref_local_bg`, `ref_fg`, `warn_box_bg`, `warn_box_border`, `warn_box_fg`, `error_fg`, `success_fg`, `star_active`, `star_inactive`, `status_added`, `status_deleted`, `status_renamed`, `status_modified`, `commit_btn_enabled`, `commit_btn_disabled`, `commit_btn_fg`, `toast_bg`, `search_match_bg`, `search_match_fg`
- **Diffs:** `diff_del_bg`, `diff_del_fg`, `diff_del_inline`, `diff_add_bg`, `diff_add_fg`, `diff_add_inline`, `diff_hunk_bg`, `diff_hunk_fg`, `diff_empty_bg`, `diff_empty_fg`, `diff_ctx_fg`
- **Conflictos de Merge:** `conflict_current_bg`, `conflict_current_fg`, `conflict_current_border`, `conflict_current_hover_bg`, `conflict_current_hover_border`, `conflict_incoming_bg`, `conflict_incoming_fg`, `conflict_incoming_border`, `conflict_incoming_hover_bg`, `conflict_incoming_hover_border`, `conflict_base_bg`, `conflict_base_fg`, `conflict_dim_bg`, `conflict_dim_fg`, `conflict_resolved_bg`, `conflict_resolved_border`, `conflict_resolved_fg`
- **Sintaxis del visor de archivos:** `syntax_keyword`, `syntax_string`, `syntax_comment`, `syntax_number`, `syntax_type`, `syntax_function`, `syntax_operator`
