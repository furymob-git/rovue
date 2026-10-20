# Rovue — spécification de refonte du dock

> **Statut** : **révisé puis implémenté.** La direction B (« Ledger ») a été choisie ; la section 5 décrit
> la version révisée qui a été écrite dans `plugin/src/UI`. Les sections A et C restent disponibles comme
> piste, elles ne sont plus implémentées.
> **Surface de relecture** : `docs/design/rovue-dock-directions.html` (ouvrir dans un navigateur).
> **Langue** : texte produit et noms de tokens en anglais ; ce document est rédigé en français.

---

## 0. Révision (à lire en premier)

| | Avant (proposition initiale) | Après (révisé) |
|---|---|---|
| Haut du dock | carte d'état + actions | **inchangé**, sauf deux retraits : plus de filet entre l'état et les actions, plus de légende « Push = disk → Studio · Pull = Studio → disk » |
| Bas du dock | 7 champs empilés (label au-dessus, valeur en dessous) | **un registre de 3 lignes** : Project, Mode, Conflicts — clé à gauche, valeur à droite, un filet par ligne |
| Legende de direction push/pull | une ligne sous les boutons | **supprimée** |
| Push / Pull | désactivés hors session | **toujours activés** ; le clic hors session est le transfert (connecter → transférer → déconnecter), avec des phases visibles |
| Journal d'activité | liste dans le panneau | **supprimée** : les mêmes lignes partent dans Output |
| Champs techniques | dans le flux principal | **déplacés dans la vue Réglages** |
| Réglages | section repliable en bas | **vue à part entière**, ouverte par un rouage |
| Retour | — | flèche à gauche, à la place du rouage |

Motif : le bas « faisait fouillis » parce qu'il empilait sept champs de même poids sous une carte très
dense. La réponse n'est pas de déplacer la carte mais de **réduire l'information affichée à ce qui se lit
d'un coup d'œil**, de **retirer tout ce qui répète** ce que la rangée de boutons dit déjà, et de regrouper
le reste dans un endroit calme.

---

## 1. Objet, méthode, limites

### 1.1 Ce que couvre ce document

Le dock Rovue (`plugin/src/UI/Panel/init.luau`), 340 × 460 flottant, mini 300 × 300, et son
alignement avec la fenêtre de différences (`plugin/src/UI/DiffModal/init.luau`, 720 × 480, mini
520 × 320). Trois directions sont proposées ; **toutes partagent la même fondation** (§2), si bien
qu'un élément ne change de nature entre les directions que par sa place dans l'arbre.

### 1.2 Ce que j'ai vérifié

- Les quatre modules sources ont été relus intégralement (`Panel`, `Components`, `Theme`, `DiffModal`)
  ainsi que `Main/init.luau` (qui fournit les gestionnaires) et `Settings/init.luau` (libellés,
  validation, valeurs par défaut).
- Les énumérations Roblox ont été confrontées à la documentation officielle publiée :
  `StudioStyleGuideColor` (**139 membres**, liste complète), `StudioStyleGuideModifier`
  (**5 membres : Default 0, Selected 1, Pressed 2, Disabled 3, Hover 4**) et `Enum.Font`
  (**BuilderSans 46, BuilderSansMedium 47, BuilderSansBold 48, BuilderSansExtraBold 49**).
  Trois conséquences directes sont détaillées en §2.2 et §2.3.
- Les quatre fichiers `init.luau` compilent (`luau-compile --only-parse`, code de sortie 0).
- Un relevé de contrôle du §3 a été refait **après** l'implémentation : la liste des 21 fonctionnalités
  a changé sur quatre lignes, et deux d'entre elles ne sont plus couvertes telles qu'elles étaient
  décrites. Le détail est en §3.1.

### 1.3 Ce que je ne peux pas vérifier

**Je ne peux pas lancer Studio ni capturer de copies d'écran depuis cet environnement.** Les maquettes
HTML sont un rendu à l'échelle 1:1 des valeurs de tokens, **pas** une capture du plugin. Restent à
vérifier sur une vraie instance Studio :

| À vérifier | Comment |
|---|---|
| Hex réels du thème sombre | `print(settings().Studio.Theme:GetColor(Enum.StudioStyleGuideColor.MainBackground, Enum.StudioStyleGuideModifier.Default))` dans un plugin de test |
| Police du chrome Studio en 2026 | comparer le titre de la fenêtre Studio avec `BuilderSans` et `SourceSans` |
| Métriques de `BuilderSans` | re-contrôler les troncatures à 300 px après bascule de police, et « Waiting… » / « Pushing… » / « Pulling… » dans les 68 px de `ACTION_BUTTON_WIDTH` |
| Le placeholder d'icône et la plomberie des assets | un id `0` ne rend rien : seul le carré blanc prouve que l'emplacement est câblé |
| Contraste de `ErrorText` à 11 px sur `MainBackground` | mesurer (voir §9) |
| Comportement au redimensionnement 300 ↔ 340 | tourner le dock pendant que les réglages sont dépliés |
| Le fondu croisé pendant un changement de thème | voir le risque 8 du §12 |

---

## 2. Fondation partagée

### 2.1 Lois de design (non négociables, appliquées aux trois directions)

1. **Un token par rôle, jamais une couleur écrite en dur.** Toute couleur vient de `Theme.bind`.
2. **Aucune bascule de mise en page selon la largeur.** Pas de seuil à 321 px, pas de reflow :
   à 300 px, un élément se tronque ou passe à la ligne, il ne se réorganise pas. C'est ce qui évite
   la classe de bug « cassé au pixel près ».
3. **Grille de 4 px, aucune exception.** Les 6 et les 10 disparaissent.
4. **Un seul rayon littéral dans le code** (`4`) ; la pilule est dérivée (`height / 2`).
5. **L'accent est unique** : le bouton Connect/Disconnect. Les liens sont la seule autre couleur
   « d'action », et seulement en `LinkText`.
6. **Studio n'anime pas son chrome** → hover, press et repli sont instantanés (0 ms).
   On n'anime que ce qui porte une information (§2.7).
7. **Aucun emoji, aucun glyphe décoratif.** Chevrons, coches et croix ne sont ni des caractères ni
   des formes tracées à la main : ce sont des `ImageLabel` dont l'id d'asset est résolu par une
   table unique (§2.8).

### 2.2 Table de tokens

**Vérifié dans l'énumération officielle :** il **n'existe pas** de token « success » ni de
« primary text » vert. `StudioStyleGuideColor` ne contient aucun membre `Highlight` (les équivalents
sont `Midlight`, `Item`, `TableItem`). La liste ne contient pas `MainButtonText`, mais elle contient
bien `DialogMainButtonText` (103) — c'est donc `DialogMainButton` qu'il faut utiliser pour le bouton
principal, comme le fait déjà `Theme`.

**Correction du 20/10 — le piège du diff.** `DiffTextAddition` (et `DiffTextDeletion`) ne sont pas
des couleurs de statut : la doc embarquée de Studio les décrit comme « the text color of added lines
in the diff view », et le dump runtime les résout à `#cccccc` — la même valeur que `MainText`. Le
vert d'un diff est dans le **fond** (`DiffTextAdditionBackground`, `#303f2c`). Les peindre sur un
point, un filet ou un `+` donnait donc du texte gris : c'était la cause du « tout est gris ». Studio
lui-même prend son vert dans Foundation, `Color.System.Success` = `#39c582`, identique en thème
clair et sombre — d'où un token `fixed` dans `Theme` (aucune API publique n'expose Foundation).

| Token | `StudioStyleGuideColor` | Modificateur | Hex sombre (confiance moyenne) | Usage |
|---|---|---|---|---|
| `Window` | `MainBackground` | Default | `#2e2e2e` | fond de la fenêtre |
| `Header` | `Titlebar` | Default | `#353535` | barre de titre du plugin, pied du DiffModal |
| `Surface` | `Dropdown` | Default | `#2b2b2b` *(non vérifié)* | carte, puce d'état |
| `SurfaceAlt` | `InputFieldBackground` | Default | `#252525` | surface enfoncée |
| `Border` | `Border` | Default | `#222222` | contour des cartes et boutons |
| `Separator` | `Separator` | Default | `#222222` | filets 1 px |
| `Text` | `MainText` | Default | `#cccccc` | corps, valeurs de champ |
| `SubText` | `SubText` | Default | `#aaaaaa` | labels de champ, URL |
| `DimmedText` | `DimmedText` | Default | `#666666` | légendes de section, texte désactivé long |
| `BrightText` | `BrightText` | Default | `#e5e5e5` | titre, libellé d'état connecté |
| `Link` | `LinkText` | Default | `#35b5ff` | liens d'action (Restore defaults, Dismiss, Details) |
| `Success` | **`fixed` `#39c582`** (Foundation `Color.System.Success`) | — | `#39c582` | marqueurs `+`, filet et point « connected » |
| `Warning` | `WarningText` | Default | `#ff8e3c` | point « connexion en cours », ligne d'état |
| `Danger` | **`ErrorText`** *(correction)* | Default | `#ff4444` | point hors ligne, ligne d'erreur |
| `WarningBarBackground` | `InfoBarWarningBackground` | Default | `#4a3417` *(non vérifié)* | bandeau d'erreur |
| `WarningBarText` | **`InfoBarWarningText`** *(ajout)* | Default | `#ff8e3c` | texte du bandeau |
| `RowHover` | **`Midlight`** *(ajout)* | Hover | — | survol d'une rangée de liste |
| `AccentRule` | **`FilterButtonAccent`** *(ajout)* | Default | — | filet 2 px de l'onglet actif |
| `Primary` / `PrimaryText` | `DialogMainButton` / `DialogMainButtonText` | Default / Disabled | `#00a2ff` / `#ffffff` | Connect / Disconnect |
| `Button` / `ButtonText` / `ButtonBorder` | `Button` / `ButtonText` / `ButtonBorder` | Default / Hover / Pressed / Disabled | `#3c3c3c` / `#cccccc` / `#2a2a2a` | Push, Pull, Save & reconnect |
| `DialogButton` / `DialogButtonText` / `DialogButtonBorder` | idem `Dialog*` | Default | — | boutons secondaires de dialogue |
| `Chip` | `FilterButtonDefault` → Hover / Checked | Default / Hover / Selected | — | chips de diff, bandeau d'onglets |
| `ChipBorder` | `FilterButtonBorder` (sélectionné : `FilterButtonBorderAlt`) | Default | — | contour des chips |
| `Input` / `InputBorder` / `InputText` / `InputPlaceholder` | `InputFieldBackground` / `InputFieldBorder` / `MainText` / `DimmedText` | Default | `#252525` / `#1a1a1a` | champs de saisie |
| `Check` / `CheckBorder` / `CheckIndicator` | `CheckedFieldBackground` / `CheckedFieldBorder` / `CheckedFieldIndicator` | Default | — | cases à cocher |
| `ScrollBar` / `ScrollBarTrack` | `ScrollBar` / `ScrollBarBackground` | Default | `#383838` / `#292929` | ascenseurs |
| `Shadow` | `DropShadow` | — | — | **réservé, ne pas utiliser** (voir §2.2.1) |

**Couleurs de thème clair** : aucune n'est vérifiée. Le plugin n'en contient aucune non plus — tout
passe par `GetColor` — mais la section « Variante claire » du HTML utilise des placeholders pour
vérifier qu'aucune surface ne devient illisible. Ils doivent être remplacés par les vraies valeurs
avant toute décision définitive.

#### 2.2.1 Corrections et ajouts justifiés

| # | Changement | Pourquoi |
|---|---|---|
| 1 | `Danger` : `DiffTextDeletion` → **`ErrorText`** | Le rôle est « erreur », pas « suppression ». `DiffTextDeletion` reste dans les rôles de diff (`DiffDeletion`). |
| 2 | `WarningBackground` → renommé **`WarningBarBackground`** + ajout **`WarningBarText`** = `InfoBarWarningText` | Un fond d'amande sans token de texte lisible est un rapport de contraste raté ; `InfoBarWarningText` existe précisément pour ça. |
| 3 | Ajout **`RowHover` = `Midlight`** | `Highlight` **n'existe pas** dans l'énumération. `Midlight` est le survol de liste de Studio. |
| 4 | Ajout **`AccentRule` = `FilterButtonAccent`**, `Accent` inchangé | Sépare le filet de sélection (onglet) du bouton principal. |
| 5 | `Shadow` / `DropShadow` marqués **réservés** | Studio ne projette pas d'ombre sur un panneau de plugin : les surfaces se séparent par `Border`. Garder le token empêche qu'on l'atteigne par erreur. |
| 6 | Repli `NEUTRAL` à remplacer | Voir §9 — un échec de l'API de thème donne aujourd'hui un panneau **entièrement gris**. |
| 7 | `Chip` : conserver le garde `if self.active ~= name` de `Components.chipGroup` | Un chip actif qui change au survol se lit comme une désélection. Le code actuel est correct ; le garder est une consigne, pas un correctif. |

### 2.3 Échelle de typo

5 pas. Le **14** et le **17** disparaissent : 14/13 sont indiscernables, et 17 ne servait qu'au glyphe
de diff.

| Nom | Taille / graisse | Emploi | Occurrences actuelles corrigées |
|---|---|---|---|
| `title` | 16 / bold | titre « Rovue », « Rovue · Settings », titre du DiffModal | 14 → 16 |
| `metric` | 15 / bold | libellé d'état (direction B), marqueur de diff | 17 → 15 (DiffModal) |
| `body` | 13 / regular | valeurs de champ, libellés de cases, texte des boutons | — |
| `control` | 12 / regular | clé du registre de session | — |
| `caption` | 11 / regular | URL, ligne d'état, diagnostics, indices | — |
| `section` | 11 / bold majuscules | « SERVER », « BEHAVIOUR », « SESSION DETAILS » | — |

Le palier « semibold » annoncé dans la première version a été **retiré** : `BuilderSansMedium` existe
mais l'échelle implémentée n'a que trois graisses (regular / bold, plus le medium réservé). Une valeur de
registre en 13 px regular et une clé en 12 px regular suffisent — le contraste de taille fait le
travail que la graisse faisait avant.

Les poids disponibles sont centralisés dans `Components.FONT` : `regular`, `medium`, `bold`. Les
boutons sont en `bold`, les puces et actions de section en `medium`, le texte saisi reste en
`regular`. **`Components.label` a `medium` pour défaut** (opt-out explicite `weight = "regular"`) :
sous 15 px, le chrome de Studio n'utilise pas Regular — Regular en 11-13 px part trop fin et se lit
« flou » à côté des libellés natifs.

**Police — `BuilderSans` confirmé, repli `SourceSans`.** Ce n'est plus une hypothèse : le Studio
installé (0.743) embarque `StudioFonts/BuilderSans-{Regular,Medium,SemiBold,Bold}.otf`, et le design
system `Foundation` livré avec Studio a `DEFAULT_TYPOGRAPHY_VARIANT = FontName.BuilderSans`.
`Enum.Font.BuilderSans` pointe sur la même famille (`rbxasset://fonts/families/BuilderSans.json`).

**Aucune API ne donne la police de Studio** : `StudioTheme` n'expose que `GetColor` (pas de `GetFont`),
et `Enum.StudioStyleGuideFont` n'existe pas (404 côté doc, absent du dump). La famille est donc
nommée dans `Components.FONT`, seul endroit à changer.

**Charset différent, écart irréductible** : le chrome Studio est dessiné par Qt, le contenu du plugin
par le moteur. Même fichier de police, deux piles de rendu — le dock sera de la même famille et de la
même graisse, jamais au pixel près du chrome.

**Et surtout : pas de `CanvasGroup`.** Le flou rapporté en run venait de là — les deux vues du dock
étaient des `CanvasGroup`, donc tout le texte passait par une texture rasterisée (et Studio réduit
cette texture quand la qualité graphique baisse). Les vues sont désormais des `Frame` nus ; la
bascule Main ↔ Settings est un simple échange de `Visible`.

```lua
-- Components/init.luau, tel qu'implémenté : le repli est structurel, pas testé.
local function pickFont(candidates: { any }): Enum.Font
    for _, font in candidates do
        if font ~= nil then
            return font
        end
    end
    return Enum.Font.SourceSans
end

Components.FONT = {
    regular = pickFont({ Enum.Font.BuilderSans, Enum.Font.SourceSans }),
    medium  = pickFont({ Enum.Font.BuilderSansMedium, Enum.Font.SourceSans }),
    bold    = pickFont({ Enum.Font.BuilderSansBold, Enum.Font.SourceSansBold }),
}
```

`pickFont` n'a pas besoin de son propre test d'erreur : sur un Studio où `Enum.Font.BuilderSans`
n'existe pas, le littéral vaut `nil`, le tableau s'arrête là et `SourceSans` est retenu.

### 2.4 Échelle d'espacement

| Pas | Emploi |
|---|---|
| 2 | retrait de la coche dans sa case de 16 px |
| 4 | pile serrée, écart entre chips/onglets |
| 6 | écart label → valeur dans une pile |
| 8 | écart entre contrôles d'une même rangée |
| 12 | marge de fenêtre, inset de carte, écart de section |
| 16 | respiration entre deux groupes majeurs |
| 72 | colonne label d'un champ (9 × 8) |

**Suppressions** : les paddings `6/12` (carte Status) et `10/12` (carte Settings) et les gaps `6`
(rangées de boutons, chips) deviennent **12 partout à l'intérieur d'une surface**, **0 pour une rangée
sans surface** (qui hérite de la marge de 12 du scroller).

### 2.5 Hauteurs et largeurs nommées

| Constante | Valeur | Remplace |
|---|---|---|
| `Components.HEADER_HEIGHT` | 48 | 56 |
| `Components.CONTROL_HEIGHT` | 26 | 26 (inchangé) |
| `Components.ROW_HEIGHT` | 22 (**minimum**, plus une hauteur fixe) | 22 fixe |
| `Components.INSET` | 12 (`WINDOW_PADDING` reste lu par les autres modules) | 12 |
| `Components.INSET * 6` | 72 | colonnes label 92 / 100 |
| `ACTION_BUTTON_WIDTH` (local `Panel`) | 68 | 100 / 76 / 76 |
| `STATE_CAPTION_WIDTH` (local `Panel`) | 88 | 108 |
| `TITLE_GUTTER` (local `Panel`) | 32 = `ICON_SIZE + 8` | gouttière pour le rouage / la flèche |
| `ICON_SIZE` | 24 | — (nouveau) |
| Hauteur des chips | 24 | 26 |

`ROW_HEIGHT` devient un **minimum** parce que le libellé « Connect automatically when Studio opens
this place » passe à la ligne à 340 px : fixer la hauteur à 22 faisait recouvrir le libellé suivant.
`Components.toggle` est désormais en `AutomaticSize = Y`, le contenu grandit et repousse le suivant.

### 2.6 Rayons

| Élément | Rayon |
|---|---|
| bouton, champ, case, carte, badge | **4** |
| puce d'état, chip, onglet | **dérivé** `math.floor(height / 2)` — jamais écrit en dur |
| filet / séparateur | n/a (1 px) |

Les valeurs `3` (inputs, cases, badges) et `11` (puce d'état) et `12` (chips) disparaissent du code.

### 2.7 Mouvement

| Élément | Propriété | Durée | Courbe | Pourquoi |
|---|---|---|---|---|
| Hover / press | — | **0 ms** | — | Studio ne transitionne pas son chrome ; un retard se lit comme un bug |
| Pulsation « connexion » | `BackgroundTransparency` 0 → 1 | 700 ms | Sine, Yoyo, ∞ | seule indication d'activité ; disparaît à l'état connecté |
| Changement de vue (rouage ↔ flèche) | `CanvasGroup.GroupTransparency` 1 → 0 | 90 ms sortie + 140 ms entrée | linéaire | le seul fondu du plugin ; il dit « on a changé d'écran » |
| Repli d'une section, rotation d'un chevron | — | **0 ms / non implémenté** | — | les sections repliables ont disparu avec la vue Réglages ; `caret` reste disponible dans `sectionHeader` mais n'est plus appelé |
| Bandeau d'erreur, comet « en cours », bascule de ligne d'état | — | **non implémenté** | — | hors périmètre, voir §12 |

**Contraintes d'implémentation** : une seule boucle `TweenService` en vie à la fois (la pulsation),
démarrée à l'entrée dans l'état `connecting` et annulée à la sortie — une `Tween` par état, pas de
`RenderStepped`. Ne pas animer la taille d'un conteneur `AutomaticSize.Y` (la `UIListLayout`
s'y opposerait) : c'est pourquoi rien d'autre n'est animé. Le changement de vue est verrouillé par un
drapeau `switching` pendant les 230 ms du fondu croisé, et `panel.destroy()` empêche le fondu de
revenir sur un panneau détruit.

Les phases de transfert ne sont pas animées non plus : **elles changent un libellé** (« Waiting… »,
« Pushing… », « Pulling… ») et l'opacité du voisin. Aucune animation, donc aucune ambiguïté possible
entre « ça bouge encore » et « c'est fini ».

### 2.8 Glyphes

Rien n'est dessiné avec un caractère non ASCII, hormis `+`, `~`, `-` dans DiffModal (ASCII sûrs). Un
glyphe est un **`ImageLabel`** : son contenu est un **id d'asset**, résolu par une table unique. Il
ne reste aucun code de dessin dans le plugin.

| Glyphe | Clé `kind` | Source visée | Pourquoi pas le caractère |
|---|---|---|---|
| chevron replié / déplié | `caret` | Lucide `chevron-right` / `chevron-down` | `▸` `▾` manquent à certaines polices Roblox → carré vide |
| flèche de retour | `back` | Lucide `arrow-left` | idem chevron |
| coche de case | `check` | Lucide `check` | `✓` : même risque, et le glyphe le plus critique du plugin |
| croix « fermer » | `close` | Lucide `x` | `×` : même risque |
| **rouage** | `gear` | Lucide `settings` | aucun : c'est l'icône de navigation, pas un symbole |
| point d'état | *(hors table)* | — | aucun ; reste un `Frame` 7×7 + `UICorner`, ou une `UIStroke` 1 px pour l'anneau |

Un seul factory : `Components.glyph(kind)` → `{ frame, kind, setToken, getToken, setKind }`. Un seul
binding de teinte (`ImageColor3`), créé une fois et **repointé** par `setToken` : un survol répété
n'empile jamais d'entrée `Theme`. `setKind` ne réécrit que l'id d'asset et laisse la teinte en place.

#### 2.8.1 Correspondance maquette → runtime

Les maquettes HTML de `docs/design/rovue-dock-directions.html` utilisent de **vrais SVG Lucide en
ligne** (licence ISC, aucune dépendance, aucun réseau) : ces noms sont la **source** des assets, et le
runtime ne les change pas. **Roblox ne sait pas rendre de l'SVG** : `ImageLabel` n'accepte que des
images rasterisées. Le runtime ne redessine donc plus rien — il résout chaque icône par son id.

Tous les ids tiennent dans une seule table, avec un seul drapeau, au même endroit :

```lua
local ICON_IDS: { [string]: number } = {
    caret = 0, back = 0, check = 0, close = 0, gear = 0,
}
local ICON_PLACEHOLDER_BG = true          -- plaque blanche opaque derrière l'image
local ICON_PLACEHOLDER_COLOR = Color3.fromRGB(255, 255, 255)
```

**Tous les ids sont à 0 aujourd'hui** : `rbxassetid://0` ne rend rien, et c'est voulu. Ce que l'on voit
est la **plaque blanche** posée par `ICON_PLACEHOLDER_BG` — un carré visible qui prouve que
l'emplacement est câblé, dimensionné et teinté, en attente d'être rempli. **Rétablir les vraies icônes
tient en une table et un drapeau** : coller les ids dans `ICON_IDS`, passer `ICON_PLACEHOLDER_BG` à
`false` — le fond devient alors transparent et seule l'icône reste. Aucun appelant ne bouge :
`iconButton` (rouage, flèche), `toggle` (coche) et `sectionHeader` (chevron) appellent
`Components.glyph` exactement comme avant.

| Icône dans la maquette | Source Lucide | Clé `ICON_IDS` | Où |
|---|---|---|---|
| rouage (ouvrir les Réglages) | `settings` — anneau + 8 lobes + cercle central | `gear` | `Components.iconButton(kind = "gear")`, bouton `SettingsButton` |
| flèche (retour) | `arrow-left` — angle + trait horizontal | `back` | `Components.iconButton(kind = "back")`, bouton `BackButton` |
| coche de case | `check` | `check` | `Components.toggle` |
| chevron de section | `chevron-right` / `chevron-down` | `caret` | `Components.sectionHeader(caret = true)` — plus appelé par le dock |
| croix « fermer » | `x` | `close` | chrome de la fenêtre de différences |
| icônes de la barre de titre de la fenêtre | `panel-bottom`, `x` | — | dessin de Studio, pas du plugin |

**Règle de correspondance** : le nom Lucide est le contrat — c'est lui qui dit quelle image fournir
pour quelle clé, et `ICON_IDS` ne fait que porter la réponse. Toute divergence entre la maquette et
l'asset retenu est un bug d'un des deux côtés. La règle « même poids de trait, même nombre de traits »
a disparu avec le dessin à la main : l'asset est pris tel quel, et `ScaleType = Fit` le tient dans le
carré du glyphe.

---

## 3. États et fonctionnalités à préserver (contrat)

Cette liste est **normative** : aucune direction ne peut la réduire.

| # | État / fonctionnalité | Où c'est aujourd'hui | Après révision |
|---|---|---|---|
| 1 | `idle` → « Disconnected » | `STATE_META.idle` | ✅ |
| 2 | `connecting` → « Connecting… » | `STATE_META.connecting` | ✅ |
| 3 | `connected` → « Connected » | `STATE_META.connected` | ✅ |
| 4 | ~~`disconnected` → « Offline »~~ | ~~`STATE_META.disconnected`~~ | ❌ **supprimé** : la boucle de reconnexion réessaie sans fin, le dock reste sur « Connecting… » (§4.3). |
| 5 | Le bouton Connect bascule son libellé Connect / Disconnect | `applyStatus` | ✅ |
| 6 | ~~Push et Pull actifs **uniquement** quand `connected`~~ | `Components.setEnabled` | ⚠️ **changé** : Push et Pull ne sont jamais désactivés (§5.6). `Panel` n'appelle plus `Components.setEnabled` ; le clic hors session *est* le transfert. |
| 7 | ~~Légende « Push = disk → Studio · Pull = Studio → disk »~~ | `ActionsHint` | ❌ **supprimée**, sur demande explicite : plus de phrase sous la rangée de boutons. |
| 8 | 7 champs en lecture : Project, Server, Mode, Conflicts, Place ID, Sync roots, Protocol | `sessionLedger` / `addDetailField` | ⚠️ **changé** : Project / Mode / Conflicts deviennent trois lignes de **registre** ; Server devient « Current server » dans la vue Réglages ; Place ID / Sync roots / Protocol passent dans « Session details ». Aucun champ supprimé, mais la présentation change (§5.2). |
| 9 | Placeholders « — » avant poignée ; `placeId == 0` → « any » ; `syncRoots == false` → « children only » ; compte de règles ; « server X / plugin Y » | `panel.setProject` | ✅ inchangé |
| 10 | URL serveur affichée dans l'entête (toujours) **et** dans la vue Réglages (« Current server »), mise à jour à l'enregistrement et à la réinitialisation | `saveSettings`, reset | ✅ inchangé |
| 11 | Réglages accessibles, repliés par défaut, bascule avec chevron | `SettingsButton` / `BackButton` | ✅ **remplacé** : plus de repli, une vue commutée par le rouage. Les réglages restent inaccessibles par défaut, ce qui était l'intention d'origine. |
| 12 | Champ hôte + placeholder `127.0.0.1`, champ port + placeholder `7683` | `hostInput`, `portInput` | ✅ |
| 13 | « Save & reconnect » et « Restore defaults » | `applyButton`, `sectionHeader(actionText)` | ✅ |
| 14 | Entrée = enregistrer (FocusLost + `enterPressed`) sur les deux champs | `FocusLost:Connect` | ✅ |
| 15 | Messages de validation (« Invalid host… », « Invalid port. Expected a number between 1 and 65535. ») | `saveSettings` | ✅ |
| 16 | Cases « Connect automatically… » et « Verbose plugin logs », persistées immédiatement | `autoConnectToggle`, `verboseToggle` | ✅ |
| 17 | Logs dans Output, filtrés par le mode verbose | `log()` | ✅ **et étendu** : les événements de connexion y passent aussi (§5.7). |
| 18 | `visibilityChanged` → état actif du bouton de barre d'outils | `GetPropertyChangedSignal("Enabled")` | ✅ |
| 19 | `panel.setProject` / `panel.log` / `panel.setVisible` / `panel.isVisible` / `panel.destroy` | API publique | ✅ + **ajouts** : `panel.setActionState`, `panel.setActionsBusy`, `panel.getActionState` |
| 20 | Dock visible au chargement, `Title = "Rovue"`, `ZIndexBehavior.Sibling` | `Panel.new` | ✅ |
| 21 | DiffModal : ouverture sur `SYNC_DIFF_REPORT`, 3 choix conservés | `Main` | ✅ |

### 3.1 Relevé après implémentation — ce qui n'est plus couvert tel que décrit

Quatre lignes du contrat ont changé de nature. Deux perdent quelque chose, et c'est **voulu** ; deux
gagnent une API. Aucune ne dispense d'un report explicite.

| Point | Constat | Où le dire |
|---|---|---|
| **#7 — légende de direction** | La chaîne n'existe plus dans le plugin (vérifié : aucune occurrence de `disk → Studio` dans `plugin/`). Push / Pull ne sont plus des mots opaques — le clic hors session *fait* le transfert, donc le sens est dans le comportement et plus dans une phrase. | §5.6, §10 |
| **#8 — forme du bloc session** | Sept champs → trois lignes de registre : pas d'en-tête de section, clé à gauche, valeur à droite, un filet par ligne. Le contenu est intégralement conservé, la **présentation** ne l'est plus. | §5.2 |
| **Journal d'activité** | La liste qui occupait le tiers inférieur du panneau est supprimée. Les mêmes chaînes sont imprimées dans Output, filtrées par le mode verbose. | §5.7 |
| **Phases de transfert** | `setActionState` / `setActionsBusy` / `getActionState` existent et fonctionnent, **mais `Main` ne les appelle pas encore** : le clic Push hors session part sur un socket fermé au lieu de connecter d'abord. C'est le seul écart fonctionnel entre la documentation et le runtime. | §5.6, §12 (risque 11) |

---

## 4. Direction A — Console

> *Piste **non implémentée**, conservée pour comparaison. La version écrite dans le code est la
> direction B révisée (§5).*

> **Le panneau que Studio aurait dessiné.** Aucune carte : éléments sur le fond de la fenêtre,
> séparés par des filets d'1 px.

### 4.1 Hiérarchie

Entête (identité + état) → actions → légende → ligne d'état → `STATUS` (7 champs) → `SETTINGS`
(replié/déplié). Le premier élément qui change est le premier élément lu.

### 4.2 Arbre

```
Root                      Window, 1×0
└── Header                Titlebar, 1×0×48
    ├── TitleRow          UIListLayout Horizontal, gap 8, VerticalAlignment.Center, 20 px
    │   ├── Title         "Rovue"      16/bold  BrightText   AutomaticSize.X
    │   └── StatusChip    Surface+Border, h 22, rayon 11 (dérivé), dot 6 + libellé 12/bold
    ├── Subtitle          Size 1,0×13   "ws://…"  11  DimmedText  TextTruncate.AtEnd
    └── Divider           1 px  Separator
└── Body                  Position 0,48   Size 1,0 × 1,−48
    └── Sections          ScrollingFrame, AutomaticCanvasSize.Y, UIPadding 12
        └── UIListLayout  Vertical, Padding 8, SortOrder.LayoutOrder
            ├── (1) Actions      h 26 · UIListLayout Horizontal gap 8
            │       ├── Connect   Size 1,0 × 26 (remplit)   DialogMainButton
            │       ├── Push      Size 0,68 × 26            Button
            │       └── Pull      Size 0,68 × 26            Button
            ├── (2) ActionsHint  h 14 · 11  DimmedText
            ├── (3) StatusLine   h 14 · 11  SubText | Warning | ErrorText
            ├── (4) Divider     1 px
            ├── (5) SectionHeader "Status" + règle
            ├── (6) StatusFields  UIListLayout Vertical Padding 0, h 22 par rangée
            │       └── Field × 7   label 0,72×1,0 (11 SubText) │ value 0,72 … 1,−72 (13 Text)
            ├── (7) SectionHeader "Settings" + caret + action "Restore defaults"
            └── (8) SettingsForm      replié par défaut
                    ├── Label "Server address (host, host:port or ws://host:port)"  11 SubText
                    ├── HostInput        1,0×22
                    ├── PortRow          label 72 + PortInput 1,−72
                    ├── SettingsError    1,0×0…16, 11 Danger, Visible=false
                    ├── ApplyButton      "Save & reconnect"  1,0×26  DialogButton
                    └── Toggle × 2       min 22, AutomaticSize.Y
```

### 4.3 Par état

| État | Chip | Ligne d'état | Connect | Push / Pull |
|---|---|---|---|---|
| `idle` | anneau `DimmedText`, « Disconnected » | « Connect to start syncing » (`SubText`) | **Connect** (primary) | actifs : hors session, le clic est le transfert one-shot |
| `connecting` | disque `Warning`, pulsation, « Connecting… » | « Connecting to ws://host:port… » (`WarningText`) | **Disconnect** (primary) — annule la tentative | actifs : ils attendent la même connexion |
| `connected` | disque `Success`, « Connected » en `BrightText` | « Connected to &lt;project&gt; · &lt;mode&gt; » (`SubText`) | **Disconnect** (primary) | actifs |

**Il n'y a pas d'état « offline ».** Une tentative qui échoue (serveur fermé, socket tombée) n'est
pas un mode : la boucle de reconnexion réessaie indéfiniment, et le dock reste sur
« Connecting… » avec le filet `Warning` et la pulsation. Le runtime reçoit bien un événement
`disconnected` entre deux tentatives — `applyStatus` le replie sur `connecting` et ne le montre
jamais. Seul `idle`, c'est-à-dire un arrêt explicite, ramène « Disconnected ».

### 4.4 À 300 px

Colonne label 72 px → 204 px pour la valeur à 300 px. `services + children, 12 rule(s)` tient
(≈ 175 px à 13 px). Une valeur réellement longue tronque proprement. Les libellés de cases passent
à la ligne : la rangée est en `AutomaticSize.Y`.

### 4.5 Forces / risques

**Forces** — zéro surface ajoutée, rien à désaccorder ; densité maximale ; le plus proche des
panneaux Studio natifs ; robuste à 300 px.

**Risques** — la ligne d'état colorée est le seul élément non plat (contraste à mesurer, §9) ; la
liste de 7 champs est volontairement sans hiérarchie interne ; les valeurs tronquées n'ont pas
d'info-bulle (info-bulle = phase 2).

---

## 5. Direction B — Ledger (révisée, **implémentée**)

> **Le haut ne bouge pas, le bas respire, les réglages deviennent une vue.**
> La carte — filet d'état, état, actions, ligne d'état — est celle validée telle quelle, **moins deux
> lignes** : le filet entre l'état et les actions, et la légende « Push = disk → Studio · Pull = Studio →
> disk ». Les deux ne disaient rien que la rangée de boutons ne disait pas déjà.

### 5.1 Ce qui change par rapport à la proposition initiale

| | Proposé | Implémenté |
|---|---|---|
| Bas du dock | 7 champs empilés (label au-dessus, valeur en dessous) | **un registre de 3 lignes** : Project, Mode, Conflicts — clé à gauche, valeur à droite, un filet par ligne, **sans en-tête de section** |
| Filet entre l'état et les actions | présent | **supprimé** — la rangée se lit seule |
| Légende de direction | sous les boutons | **supprimée** |
| Journal d'activité | liste dans le panneau | **supprimé** — les mêmes lignes vont dans Output (§5.7) |
| Push / Pull | désactivés hors session | **toujours activés**, avec des phases transitoires (§5.6) |
| Place ID / Sync roots / Protocol | dans le flux | **vue Réglages**, section « Session details », 11 px, `SubText` |
| Serveur | champ de la liste | **vue Réglages**, « Current server » au-dessus de l'adresse éditable |
| Réglages | section repliable | **vue**, ouverte par un rouage, fermée par une flèche |

Le reste du bas de la fenêtre est **volontairement vide** : c'est la contrepartie directe du problème
« ça fait fouillis ». Aucun contenu de remplissage n'a été ajouté pour meubler.

### 5.2 Vue principale

```
Root                      Window, 1×0
└── Header                Titlebar, 1×0×48
    ├── Title             "Rovue"      16/bold  HeaderText   (0,12) w 1,−44
    ├── Subtitle          "ws://…"     11       SubText      (0,32) w 1,−44
    ├── SettingsButton    iconButton "gear" 24×24, à (1,−24,0,6)  — collé au bord droit
    ├── BackButton        iconButton "back" 24×24, à (12,6)        — masqué, visible en vue Réglages
    └── Divider           1 px
└── Body → MainView (CanvasGroup) → Scroll (UIPadding 12, UIListLayout gap 16)
    ├── ConnectionCard    Card (HeaderSection) + Border, rayon 4, AutomaticSize.Y
    │   ├── StateRule     1×2, Success | Warning | Error | Dimmed  (hors padding : cale en haut)
    │   └── Content       UIPadding(14,12,12,12) + UIListLayout gap 8
    │       ├── StateRow      h20 : StateMark 7px (0,6) · StateLabel 15/bold (0,15) w 1,−(15+40+8)
    │       │                  · OverflowFrame 40×24, glyph "···" 16 centré (les deux largeurs)
    │       ├── Actions        h26 · UIListLayout gap 8   — AUCUN filet au-dessus
    │       │   ├── Connect    1,0×26   DialogMainButton (libellé Connect / Disconnect)
    │       │   ├── Push       0,68×26  Button — toujours activé
    │       │   └── Pull       0,68×26  Button — toujours activé
    │       └── StatusLine     h14  11 SubText | Warning | Error
    └── SessionLedger     Components.ledger : UIListLayout gap 0, rangées de 24 px + filet 1 px
        ├── Project      clé 12 SubText (colonne 72) / valeur 13 BrightText, alignée à droite
        ├── Mode         clé 12 SubText / valeur 13 MainText
        └── Conflicts    clé 12 SubText / valeur 13 MainText
```

**Écarts assumés par rapport au premier Treeshot** : pas de `Rule` entre `StateRow` et `Actions`, pas
d'`ActionsHint`, pas de `SectionHeader "Session"` au-dessus du registre. Les deux premiers retraits
étaient demandés explicitement ; le troisième est une conséquence : un en-tête « SESSION » au-dessus de
trois lignes ajoutait exactement le bruit que la révision supprime.

**Rythme** : 16 px entre deux groupes, 8 px à l'intérieur de la carte, 12 px de marge de fenêtre, 14 px
au-dessus du filet d'état (12 de respiration + 2 de filet).

### 5.3 Vue Réglages

Commutée par `setView` : les deux vues existent en permanence dans deux `CanvasGroup`, elles ne sont
jamais reconstruites, donc aucune saisie, case cochée ou position de défilement ne peut être perdue.

```
SettingsView (CanvasGroup, masqué) → Scroll (UIPadding 12, gap 16)
├── SectionHeader "Server" + action "Restore defaults" (Link)
├── ServerCard            Card (HeaderSection) + Border, rayon 4, UIPadding 12, gap 8
│   ├── CurrentServer     11 SubText   (remplace le champ Server)
│   ├── ServerValue       11 Link, TextWrapped   ← la valeur `Server` d'origine
│   ├── HostLabel         11 SubText, TextWrapped
│   ├── HostInput         1,0×22
│   ├── PortRow           label 72 + PortInput
│   ├── SettingsError     hauteur 0 si vide, sinon AutomaticSize.Y, 11 Danger
│   └── ApplyButton       "Save & reconnect"  1,0×26  DialogButton
├── SectionHeader "Behaviour"
├── Behaviour             AutoConnect + Verbose, UIListLayout gap 8
├── SectionHeader "Session details"
├── SessionDetails        Place ID / Sync roots / Protocol, gap 4, 11 px, DimmedText + SubText
└── DetailsHint           "Read-only: these values come from the server handshake."
```

Le titre de l'entête passe de `Rovue` à `Rovue · Settings`, le rouage disparaît et la flèche apparaît
à gauche (12 + 24 + 8 = 44 d'inset pour le titre). L'URL reste affichée dans les deux vues : on sait
toujours quel serveur on regarde.

### 5.4 Navigation

| Élément | Géométrie | Glyphe |
|---|---|---|
| Ouvrir les réglages | bouton 24×24 en haut à **droite**, `x = 1 − 24` (donc collé au bord droit) | rouage : asset Lucide `settings`, chargé par l'`ImageLabel` du glyphe |
| Revenir | bouton 24×24 en haut à **gauche**, `x = 12` | flèche : asset Lucide `arrow-left` |
| Survol | plaque `RowHover` (Midlight) + glyphe `SubText → BrightText` | modificateur Studio, aucune couleur inventée |

Le passage est un fondu croisé : 90 ms de sortie, 140 ms d'entrée, `GroupTransparency`. Un verrou
(`switching`) ignore les clics pendant les 230 ms, et `panel.destroy()` annule les tweens en vol.
Rien d'autre n'est animé (ni la carte, ni les boutons, ni les phases de transfert), comme dans Studio.

### 5.5 Pourquoi un registre plutôt que des champs

Le bloc « Session » a d'abord été écrit comme trois paires **label au-dessus / valeur en dessous**
(`Components.field(stacked = true)`). À 340 px, trois paragraphes de deux lignes lu comme un brouillon de
formulaire : c'est précisément le « ça fait fouillis » signalé. Le registre inverse la lecture :

- **clé à gauche, valeur à droite** — une ligne par fait, l'œil suit la colonne des clés et trouve les
  valeurs sans les chercher ;
- **une ligne = une hauteur** — plus de hauteurs variables, donc rien à recalculer à 300 px ;
- **valeur alignée à droite** — les valeurs se comparent d'un coup (elles ont le même format : nom,
  mode, nombre) ;
- **troncature plutôt que passage à la ligne** — un fait long belongs aux diagnostics, qui vivent dans
  la vue Réglages en champs empilés et peuvent donc se déplier ;
- **pas d'en-tête de section** — la carte au-dessus est déjà le titre du bloc ; `SESSION` au-dessus de
  trois lignes n'était qu'un bruit de plus.

Le registre est construit par `Components.ledger`, qui renvoie un objet `{ frame, add(name, label, token) }`.
`add` renvoie l'étiquette de valeur, ce qui permet à `panel.setProject` de la réécrire sans chercher
l'instance.

### 5.6 Push et Pull : toujours activés, avec des phases

**Décision** : hors session, cliquer sur Push ou Pull **n'est pas** une erreur, c'est le transfert.
Le clic connecte, fait le transfert, puis se déconnecte (une session `autoConnect` déjà vivante n'est
pas coupée). Si le serveur n'est pas démarré, la connexion attend — comme le push/pull du terminal.

Conséquence d'interface : les deux boutons **ne sont jamais désactivés**. `Components.setEnabled` n'est
plus appelé par `Panel` sur cette rangée ; `Components.setMuted` prend le relais.

#### Les trois phases

| Phase | Libellé du bouton | Lecture |
|---|---|---|
| `idle` | `Push` / `Pull` | au repos, cliquable |
| `waiting` | `Waiting…` | le clic est arrivé serveur éteint ; la connexion est en cours, le transfert est mis en file |
| `acting` | `Pushing…` / `Pulling…` | la requête est partie, on attend l'ACK |

Pendant qu'une phase est active, **le voisin garde toutes ses couleurs Studio** — seule son opacité
baisse — mais perd son clic (`TextTransparency = 0.4`, `Active = false`) et conserve son libellé de
repos. Un seul transfert à la fois : deux transferts empilés derrière des libellés indiscernables
seraient pires qu'un clic ignoré.

`Waiting…` est partagé par Push et Pull : les deux attendent la même chose.

#### La couture avec `Main`

Le panneau ne connecte pas, n'envoie pas et ne compte rien. Il expose :

```lua
panel.setActionState(action: "push"|"pull", phase: "idle"|"waiting"|"acting")
panel.setActionsBusy(busy: boolean)   -- forme grossière : true = les deux passent en "acting"
panel.getActionState(action): string  -- "idle" | "waiting" | "acting"
```

`setActionState` valide ses deux arguments et **avertit sans rien changer** sur une action ou une phase
inconnue, pour qu'une faute de frappe côté `Main` ne puisse pas laisser un état à moitié rendu. Un
`action` ou un `phase` inconnu journalise un `warning` et laisse les boutons exactement comme ils
étaient. `Main` est seul à décider quand une phase se termine (ACK, échec, déconnexion).

`ACTION_BUTTON_WIDTH` vaut 68 px précisément pour que « Waiting… », « Pushing… » et « Pulling… » tiennent
là où « Push » tenait — à vérifier sur une vraie police (§1.3).

### 5.7 Les événements de connexion partent dans Output

Le panneau avait une liste d'activité qui occupait le tiers inférieur de la fenêtre : sur un dock de
460 px, c'était le premier élément à sacrifier et il n'apportait rien de plus que la console. Elle est
supprimée. Les mêmes chaînes partent dans Output, via `log(level, message)`, avec le filtre verbose déjà
en place (`Verbose plugin logs`, ou un serveur démarré avec `--verbose`) : **une session normale se
tait**, et « activer les journaux » dans les réglages fait revenir les lignes de progression.

| État | Ligne imprimée | Niveau |
|---|---|---|
| `connecting` | `Connecting to the Rovue server…` | info |
| `connected` | `Connected to the Rovue server` | success |
| `idle` | `Connect to start syncing` | info |

La ligne d'état dans la carte **résume** ces mêmes événements ; elle ne les remplace pas. C'est elle qui
nomme le projet après la poignée : `Connected to Rovue 0.4.0 merge mode`.

### 5.8 Coût / bénéfice

**Gagné** : le bas n'est plus un mur de sept champs ; la carte ne répète plus deux fois la même
information ; les réglages ne peuvent plus pousser les boutons hors de l'écran (impossible, pas
seulement improbable) ; un seul endroit de configuration, une seule façon d'y entrer et d'en sortir ;
Push et Pull ne sont jamais morts.

**Coût / risque** : les trois champs de diagnostic ne sont plus visibles sans ouvrir les réglages ; le
rouage est un emplacement d'icône dont le rendu n'est pas encore prouvé (un asset à id 0 ne rend rien,
risque 1 du §12) ; la vue Réglages défile à 340 px (attendu, l'ascenseur est visible) ; « toujours
activé » impose que l'orchestration soit réelle, sinon le clic part dans le vide (risque 11 du §12).

### 5.9 Adaptivité de la rangée d'actions (largeur étroite)

La rangée **Connect / Push / Pull** s'adapte à la largeur réelle du dock sans seuil magique.

**Seuil calculé** : `2 * ACTION_BUTTON_WIDTH + 2 * Components.SPACING + MIN_CONNECT_WIDTH`
= `2 * 68 + 2 * 8 + 88` = **240 px**.

| Mode | Condition | Affichage |
|---|---|---|
| **Large** | `actions.AbsoluteSize.X >= 240` | Connect (flex, largeur = `1 − (2×68 + 2×8)`) + Push (68 px) + Pull (68 px) visibles. **Légende d'état supprimée** — le libellé d'état prend toute la place libérée. L'affordance « ··· » reste visible : elle ne dépend pas de la largeur. |
| **Étroit** | `actions.AbsoluteSize.X < 240` | Push / Pull masqués (`Visible = false`). Connect occupe toute la largeur (`1,0`). L'affordance **« ··· »** garde son emplacement dédié (largeur `OVERFLOW_AFFORDANCE_WIDTH` = 40 px, cadre 24×24 centré verticalement, glyph 16 px centré, plaque `RowHover` arrondie au survol). |

L'affordance « ··· » n'est plus un simple libellé caption : c'est une **cible de clic carrée de 24×24 px** (rayon `Components.RADIUS` = 4), verticalement centrée dans la rangée d'état (hauteur 20 px → décalage −2 px), avec le glyph « ··· » 16 px centré dedans. Les points médians sont choisis plutôt que `…` : le caractère ellipsis pose sur la ligne de base et se lit comme une tache dans une boîte de 24 px. Au repos : `DimmedText` sur fond transparent. Au survol : glyph `SubText` + plaque `RowHover` (Midlight, Hover modifier) qui la fait lire comme un bouton. `ZIndex` : plaque = celui du cadre, glyph +1, bouton +2 — la plaque au-dessus du bouton volerait le survol et ferait clignoter l'affordance. Son clic appelle `opts.onOverflow()` — une option du constructeur `Panel.new(plugin, networkClient, handlers, { onOverflow = ... })`. Quand `onOverflow` est absent, l'affordance est inerte : c'est la couture que `Main` viendra brancher (création d'un `PluginMenu` avec Connect / Push / Pull).

La largeur du label d'état (`StateLabel`) ne change pas : sa réservation de `OVERFLOW_AFFORDANCE_WIDTH + 8` px à droite est conservée dans les deux modes, donc aucun reflow du texte d'état.

`panel.setActionState` / `panel.setActionsBusy` continuent de fonctionner dans les deux modes (ils touchent `pushButton` / `pullButton` ; les masquer ne produit jamais d'erreur), et les libellés/phases restent reflétés quand le dock s'élargit en cours de transfert.

L'observation de la largeur utilise `actions:GetPropertyChangedSignal("AbsoluteSize")` + une évaluation initiale via `task.defer`. Une garde `if width == 0 then return end` évite un layout fantôme au premier passage (AbsoluteSize peut être 0 avant le premier layout pass).

---
## 6. Direction C — Ribbon

> *Piste **non implémentée**, conservée pour comparaison. Son idée utile — un vrai troisième panneau
> dans le dock — reste la bonne réponse le jour où il y en aura un.*

> **Trois panneaux, une seule truth line.** Bandeau d'onglets (tokens `FilterButton*`), état
> permanent en haut.

### 6.1 Correspondance des états

« Réglages dépliés » = **onglet `Settings` sélectionné**. Le formulaire ne dépend pas de l'état de
connexion, il est donc montré une fois ; les trois états sont montrés sur l'onglet `Sync`.

### 6.2 Arbre

```
Root
├── Header  48   TitleRow : Title + StatusChip · Subtitle : URL
├── TabRow  38   UIListLayout Horizontal gap 4, UIPadding(8,12,0,12)
│   └── Tab × 3      "Sync" "Details" "Settings"   h 24, rayon 12 (dérivé)
│                    Chip token ; filtre accent 2 px sous l'onglet actif
│   └── Divider      1 px
└── PaneStack        3 Frames, un seul Visible ; UIListLayout interne, UIPadding 12
    ├── SyncPane
    │   ├── Banner        WarningBarBackground + WarningBarText + lien "Dismiss"
    │   ├── ConnectButton 1,0×30 primary
    │   ├── StatusLine    11
    │   ├── SectionHeader "Transfer"
    │   ├── TransferRow   "Push to Studio" | "Pull to disk"  (1,0×28 chacun)
    │   ├── ActionsHint   11
    │   └── SectionHeader "Session" + lien "Details"
    │       └── SessionSummary  "Rovue 0.4.0 · merge mode · 3 conflicts"  11 SubText
    ├── DetailsPane
    │   ├── SectionHeader "Session"
    │   ├── StackedField × 7
    │   └── Hint "Read-only: these values come from the server handshake."
    └── SettingsPane
        ├── SectionHeader "Server" + "Restore defaults"
        ├── Label + HostInput + PortRow + ApplyButton
        └── SectionHeader "Behaviour" + Toggle × 2
```

### 6.3 Ce que ça achète / ce que ça coûte

**Achète** : aucune information n'est inaccessible, aucun défilement horizontal, libellés longs
possibles (« Push to Studio »), et surtout **les réglages ne peuvent structurellement pas pousser les
actions hors de l'écran** — le problème historique du dock à 340 px disparaît par construction.

**Coûte** : les 7 champs passent à un clic ; le bandeau d'onglets prend 38 px de hauteur utile ;
c'est la seule direction qui introduit de la navigation, à tester à 300 px.

---

## 7. Alignement DiffModal (notes seulement)

Aucun redessin. Trois corrections de géométrie pour consommer la même fondation :

1. **Pied** : `Position = UDim2.new(0,0,1,−FOOTER_HEIGHT)` + boutons à `1,−400` / `1,−200` →
   `Root` reçoit un `UIListLayout` vertical (Entête / Liste / Pied, `LayoutOrder` 1-2-3), la liste
   garde `Size = UDim2.new(1, 0, 1, −(HEADER+FOOTER))`, le pied devient un `UIListLayout`
   horizontal avec `UIPadding(12,12,12,12)` et un cluster aligné à droite
   (`Cancel` 76 px · `Keep Studio` 132 px · `Keep Disk` 124 px). 12 + 28 + 12 = 52 : le pied tient
   pile dans `FOOTER_HEIGHT`.
2. **Rangée chips + recherche** : `Position = UDim2.new(1,−168,0,53)` → un `UIListLayout`
   horizontal (gap 8) posé à `(INSET, 52)` avec `Chips = Size UDim2.new(1,−(152+8),0,24)` et
   `Search = Size UDim2.new(0,152,0,22)`. Fin du `1,−168` et du `−160` écrit en dur.
3. **Textes** : le libellé long « Keep Studio (pull to disk) » disparaît au profit d'une phrase
   unique dans le sous-titre (« Keep Studio writes Studio over disk; Keep Disk writes disk over
   Studio. ») ; marqueur de diff 17 → **15** (échelle), reste en ASCII `+ ~ -` ; les libellés de
   boutons à 192 px deviennent 132 / 124 px, ce qui fait tenir le cluster à **520 px** de large.

Le DiffModal consomme donc exactement la même fondation que le dock — `Components.INSET`, `TYPE`,
`FONT`, `RADIUS`, tokens de thème. Rien n'y est restitué à la main.

---

## 8. Résolution des points à trancher

**Les dix premiers sont implémentés.** Trois ont changé de forme par rapport à la proposition initiale,
et une a été trouvée en route. Trois points sont venus de la revue utilisateur et sont listés ensuite.

| # | Problème | Résolution implémentée | Fichier |
|---|---|---|---|
| 1 | Puce d'état en absolu, couplée au titre (`1,−120`, `1,−140`, largeurs 108/120/140) | La puce disparaît : l'état vit dans la carte, et l'entête ne garde que le titre, l'URL et deux boutons icône de 24 px (une seule gouttière nommée 32). Plus aucun nombre magique. | `Panel` |
| 2 | Rayons 3 / 4 / 11 / 12 | Un seul littéral : `Components.RADIUS = 4`. La pilule est dérivée (`math.floor(h/2)`), plus jamais écrite. | `Components` |
| 3 | Pas d'échelle de typo | `Components.TYPE = { title=16, metric=15, body=13, control=12, caption=11, section=11 }`. Aucun `TextSize` littéral ne subsiste hors de la table. | `Components` |
| 4 | Casse « STATUS » vs « SETTINGS ▾ » | `sectionHeader` reste le seul propriétaire de la casse ; plus aucune chaîne majuscule n'est écrite à la main. Le chevron est un asset, et il ne sert plus qu'aux sections repliables (la vue Réglages a remplacé le seul cas d'usage). | `Components`, `Panel` |
| 5 | Insets de carte 6/10/12 | **12 partout** à l'intérieur d'une surface (14 en haut de la carte de connexion, pour loger le filet d'état). | `Panel`, `DiffModal` |
| 6 | Gaps 6 vs 8 | 8 entre contrôles, 8 entre groupes, 4 entre les diagnostics de session, 0 dans une liste à filets. | `Panel`, `Components`, `DiffModal` |
| 7 | Gouttière 92 / 100 px | `Components.INSET * 6` = 72 partout où une colonne est nécessaire (libellé « Port », clé du registre, variante non empilée de `field`). Les diagnostics de la vue Réglages sont **label au-dessus**, donc sans colonne. | `Components`, `Panel` |
| 8 | Pied de DiffModal en absolu | `UIListLayout` vertical sur `Root` + pied en `UIListLayout` horizontal aligné à droite, plus aucun `Position` absolu. | `DiffModal` |
| 9 | `TextSize` dispersés | Table `Components.TYPE`, y compris dans DiffModal (marqueur 17 → `metric` = 15, chips, recherche). | les trois fichiers |
| 10 | Aucun récit en dock pour connexion / erreurs | **Ligne d'état unique** dans la carte, colorée par état, remplacée à chaque transition ; elle nomme le projet après la poignée. Le journal complet reste dans Output. | `Panel` |

### 8.1 Points venus de la revue

| # | Problème | Résolution implémentée | Fichier |
|---|---|---|---|
| 11 | « en dessous je trouve ça fait fouillis (genre dans session etc…) » | Sept champs empilés → **registre de 3 lignes** (clé à gauche, valeur à droite, filet par ligne, sans en-tête de section). | `Components.ledger`, `Panel` |
| 12 | « Remove the *Push = disk → Studio · Pull = Studio → disk*, and remove the line above the Connect push pull buttons » | Les deux sont **supprimés** : plus d'`ActionsHint`, plus de `Rule` dans `ConnectionCard`. La rangée se lit seule. | `Panel` |
| 13 | « For the push/pull buttons, when not connected I would like them to still be enabled » | Les deux boutons ne sont plus désactivés ; le clic hors session *est* le transfert. Phases `idle` / `waiting` / `acting` exposées par `panel.setActionState`. **L'orchestration reste à écrire dans `Main`** (risque 11 du §12). | `Panel`, `Components.setMuted` |
| 14 | « un rouage propre en haut à droite, et quand on clique dessus ça met une nouvelle interface dans le dock » | `SettingsButton` (`kind = "gear"`) en haut à droite ; le clic remplace le contenu par la vue Réglages, la flèche qui prend sa place revient. | `Panel`, `Components.iconButton` |
| 15 | « For all icons in the preview use svg you find on the web » | Les maquettes HTML passent en **vrais SVG Lucide en ligne** (`settings`, `arrow-left`, `check`, `panel-bottom`, `x`) ; plus aucun `url(data:…)`, plus aucune police d'icônes. Le runtime, lui, ne sait pas rendre de l'SVG : les noms Lucide de la maquette sont repris tels quels comme source des assets, et la table §2.8.1 dit quelle clé porterait lequel. | `docs/design/rovue-dock-directions.html` |
| 16 | « ne met pas les petit chiffre de notif, dans les bulle bleue c'est useless » | Les **pastilles numérotées** posées sur les maquettes sont retirées, ainsi que la colonne `#` des trois tableaux de décisions : un chiffre ne renvoie plus nulle part, il n'est que du bruit. Les explications, elles, restent — c'est le tableau qui porte la décision, pas l'annotation. | `docs/design/rovue-dock-directions.html` |
| 17 | « en disconnected trouve un meilleur subtext que "Sync stopped" trouve un petit text propre clean » | La ligne d'état au repos devient **« Connect to start syncing »**. « Sync stopped » ne décrivait qu'une absence ; la nouvelle phrase dit ce que le lecteur peut y faire — et le bouton juste au-dessus est celui qui le fait. Le libellé `Disconnected` et la légende `no session` ne changent pas. | `Panel` (`STATE_META.idle.line`, le texte initial de `StatusLine`, la table `OnStateChanged`) |

**Bonus, trouvé pendant l'implémentation** : `Components.divider` ne lisait que `props.position`,
`props.size` et `props.name` en minuscules alors que tous les appelants écrivent `Position`, `Size`
et `Name`. Chaque filet était donc rendu en haut de son parent au lieu du bas — invisible en haut d'un
entête, quasi invisible en haut d'une ligne de diff, mais bien réel. La factory accepte désormais
les deux orthographes, comme toutes les autres.

**Non implémenté (volontairement)** : le bandeau d'erreur `InfoBarWarningBackground` prévu au point 10.
Il supposerait de brancher `panel:setError(...)` depuis `Main`, donc de modifier un module hors du
périmètre autorisé. Les deux abandons de session (place ID, protocole) restent donc uniquement dans
Output, comme avant.

---

## 9. Cartographie d'implémentation

### 9.1 `Components` — table de constantes

```lua
Components.RADIUS = 4
Components.SPACING = 8
Components.GAP_TIGHT = 4
Components.GAP_SECTION = 16
Components.INSET = 12              -- WINDOW_PADDING reste lu par les autres modules
Components.ROW_HEIGHT = 22         -- minimum, plus une hauteur fixe
Components.CONTROL_HEIGHT = 26
Components.HEADER_HEIGHT = 48
Components.ICON_SIZE = 24
Components.CARD_PADDING = 12
Components.TYPE = { title=16, metric=15, body=13, control=12, caption=11, section=11 }
Components.FONT = {
    regular = pickFont({ Enum.Font.BuilderSans, Enum.Font.SourceSans }),
    medium  = pickFont({ Enum.Font.BuilderSansMedium, Enum.Font.SourceSans }),
    bold    = pickFont({ Enum.Font.BuilderSansBold, Enum.Font.SourceSansBold }),
}
```

`pickFont` lit un tableau de candidats : sur un Studio où `Enum.Font.BuilderSans` n'existe pas,
le littéral est `nil`, `ipairs` s'arrête et c'est `SourceSans` qui est retenu. Aucune détection
d'erreur n'est nécessaire.

### 9.2 `Components` — factories ajoutées

| Factory | Rôle |
|---|---|
| `Components.glyph(props)` | Un `ImageLabel` de la taille du glyphe (`ScaleType = Fit`) affichant l'asset de la clé `kind` : `caret`, `back`, `check`, `close`, `gear`. Les ids sont résolus par la table `ICON_IDS` (§2.8.1) ; tant que `ICON_PLACEHOLDER_BG` est vrai, l'image est posée sur une plaque blanche opaque. La teinte est un seul binding `ImageColor3`, créé une fois et repointé par `setToken` (`SubText` par défaut) ; `setKind` ne réécrit que l'id. Renvoie `kind` / `setToken` / `getToken` / `setKind`. |
| `Components.iconButton(props)` | Zone cliquable 24×24, plaque de survol `RowHover`, glyphe `SubText → BrightText`, `onClick`, `setVisible`, `setEnabled`. Aucun caractère, aucune police : un asset, et rien d'autre. |
| `Components.ledger(props)` | Le registre : rangées de 24 px, clé 12 px dans une colonne de 72 px, valeur 13 px alignée à droite, filet 1 px sous chaque ligne. Renvoie `{ frame, add(name, label, token?) }`, et `add` renvoie l'étiquette de valeur. |
| `Components.setMuted(button, muted)` | Atténue **sans désactiver** : `TextTransparency 0.4`, `Active = false`, couleurs Studio conservées. C'est ce qui remplace `setEnabled` sur la rangée Push / Pull. |
| `Components.setButtonLabel(button, text)` | Réécrit le libellé d'un bouton `Components.button` ; renvoie `false` si le bouton est inconnu (permettant à l'appelant de ne pas réécrire une instance morte). |
| `Components.stateMark(props)` | Disque plein ou anneau selon l'état, + pulsation 700 ms **uniquement** pendant `connecting` (`TweenService` créé et annulé à chaque changement d'état). |
| `Components.statusLine(props)` | Une ligne, `set(texte, token)`. |
| `Components.field(props)` | Ajoute `stacked = true` : label au-dessus, valeur qui passe à la ligne. Renvoie `row, value, label`. |

### 9.3 `Components` — signatures modifiées

- `Components.label` : `weight = "regular" | "medium" | "bold"` (remplace `bold`), `textSize` par
  défaut = `TYPE.body`.
- `Components.panel` : renvoie `(frame, binding)` ; le second retour sert aux plaques interactives.
  `token = "Card"` par défaut (= `HeaderSection`, la teinte *relevée*) ; `Dropdown` a été écarté car
  c'est une teinte d'**inset**, à quelques valeurs du fond, et la carte s'y enfonçait au lieu de se
  détacher.
- `Components.input`, `Components.button`, `Components.badge` : rayon 4, typo et police issues des tables.
- `Components.toggle` : `AutomaticSize.Y` (le libellé « Connect automatically… » passe à la ligne à
  340 px), coche rendue par l'asset `check` au lieu du caractère `✓`.
- `Components.sectionHeader` : `caret = true` ajoute le glyphe `caret` et renvoie un troisième retour ;
  `actionText` passe de 56 à 96 px de large. Le reste de l'API est inchangé.
- `Components.chipGroup` : hauteur 24 (pilule 12), `FilterButtonBorderAlt` sur le chip actif.
- `Components.divider` : accepte `Position` et `position` (voir §8).
- `Components.virtualList` : `spacing` par défaut 0, lignes à `1, −SPACING` pour dégager l'ascenseur.
- `Components.setEnabled` : **inchangé**, mais plus appelé par `Panel` sur Push / Pull — voir §5.6.
- `Components.clear`, `corner`, `stroke`, `padding`, `frame`, `virtualList` : inchangés.

### 9.4 `Theme` — tokens

Ajouts : `WarningBarBackground`, `WarningBarText` (`InfoBarWarningText`), `RowHover` (`Midlight`),
`AccentRule` (`FilterButtonAccent`), `DiffDeletion`. Correction : `Danger` pointe désormais sur
`ErrorText` et non `DiffTextDeletion`. `ChipBorder` gagne une variante sélectionnée.

**Repli par rôle** : la table `FALLBACK` reprend les valeurs sombres de chaque rôle. Si l'API de thème
est indisponible, le plugin s'affiche en thème sombre Studio au lieu de virer au gris uniforme.

### 9.5 `Panel` — vue d'ensemble

- `buildView(name)` : `CanvasGroup` + `ScrollingFrame` (`UIPadding 12`, `UIListLayout` gap 16) + compteur
  d'ordre. Deux instances créées une fois pour toute la vie du dock.
- `buildCard(parent, name, order, topPadding)` : surface + boîte `Content` paddingée qui porte son propre
  `UIListLayout` gap 8. La boîte séparée est ce qui permet au filet d'état de 2 px de reposer à plat
  sur le bord arrondi au lieu d'être repoussé par le padding.
- `showSettings()` / `showMain()` : au-delà de `setView`, elles commutent le rouage et la flèche
  (`setVisible` — **pas** `setEnabled`, qui ne ferait que changer la zone cliquable), et le titre
  (« Rovue » ⇄ « Rovue · Settings ») avec son inset de 44 px pour dégager la flèche.
- `setView(target)` : fondu croisé 90/140 ms, verrou pendant 230 ms, annulation si le panneau est détruit.
- `applyStatus(connectionState)` : met à jour en un seul passage le libellé, sa couleur, la légende de
  droite, la marque d'état, le filet d'état et la ligne d'état, plus le libellé Connect / Disconnect.
  **Elle ne touche plus à l'activation de Push / Pull** — ils sont toujours disponibles.
- `applyActionPresentation()` : c'est le seul endroit qui écrit un libellé de bouton de transfert.
  Pour chaque action, il choisit `ACTION_BUSY_LABEL[action][phase]` ou `ACTION_LABEL[action]`, puis
  applique `Components.setMuted(button, actionsBusy())` — si l'un des deux est en cours de vol, le
  voisin perd son clic tout en gardant son libellé de repos.
- `panel.setActionState(action, phase)` / `panel.setActionsBusy(busy)` / `panel.getActionState(action)` :
  la couture exposée à `Main` (§5.6).
- `panel.setProject` met à jour les 6 valeurs (`projectValue`, `modeValue`, `conflictsValue`,
  `placeValue`, `scopeValue`, `protocolValue`) et reconstruit le résumé projet utilisé par la ligne
  d'état.
- `log(level, message)` : le seul chemin vers Output. Filtre : seuls `warning` et `error` passent
  toujours ; `info` et `success` exigent `verbose` (réglage, ou `IsVerbose()` du client réseau).

### 9.6 `DiffModal`

Racine en `UIListLayout` vertical (Entête / Liste / Pied), pied aligné à droite, rangée de filtres en
`UIListLayout` horizontal, marqueur de diff à `TYPE.metric`, libellés de boutons courts et phrase
d'explication unique dans le sous-titre. La virtualisation, les filtres et les trois choix sont
inchangés.

---

## 10. English copy slots

Chaque chaîne affichée par le panneau, dans l'ordre où on la rencontre. Les lignes barrées sont des
chaînes **qui ont existé et qui ne sont plus là**.

| Slot | Texte | Remarque |
|---|---|---|
| Dock title | `Rovue` | inchangé |
| Header, vue principale | `Rovue` | |
| Header, vue Réglages | `Rovue · Settings` | le contexte reste explicite |
| Header subtitle | `ws://<host>:<port>` | visible dans les deux vues, via `Settings.serverUrl` |
| State label | `Disconnected` / `Connecting…` / `Connected` | plus de libellé « Offline » |
| ~~State caption~~ | ~~`no session` / *(vide)* / `live session` / *(vide)*~~ | **supprimée** — l'emplacement droit de la rangée d'état ne porte plus que l'affordance « … » (cible 24×24, `DimmedText` → `SubText` + `RowHover` au survol) |
| Status line, idle | `Connect to start syncing` | l'unique ligne qui donne un ordre au lieu de décrire une absence ; le bouton juste au-dessus est celui qui exécute |
| Status line, connecting | `Connecting to <url>…` | |
| Status line, connected | `Connected to <project> <version> <mode> mode` | nommage le projet après la poignée |
| Connect button | `Connect` / `Disconnect` | `Connect` **uniquement** en `idle` : dès la première tentative le bouton dit `Disconnect` et annule la session |
| Push / Pull, au repos | `Push` / `Pull` | inchangé |
| Push / Pull, en attente | `Waiting…` | partagé par les deux transferts : les deux attendent la même chose |
| Push / Pull, en cours | `Pushing…` / `Pulling…` | 68 px choisis pour que le mot long tienne là où « Push » tenait |
| ~~Actions hint~~ | ~~`Push = disk → Studio · Pull = Studio → disk`~~ | **supprimé** |
| Section, vue principale | *(aucune)* | le registre n'a pas d'en-tête de section |
| Section, réglages | `SERVER`, `BEHAVIOUR`, `SESSION DETAILS` | |
| Ledger rows, vue principale | `Project`, `Mode`, `Conflicts` | |
| Fields, réglages | `Current server`, `Server address (host, host:port or ws://host:port)`, `Port`, `Place ID`, `Sync roots`, `Protocol` | `Server` devient `Current server` |
| Settings buttons | `Save & reconnect`, `Restore defaults` | `Restore defaults` devient un lien de section |
| Toggles | `Connect automatically when Studio opens this place`, `Verbose plugin logs` | inchangés |
| Errors | `Invalid host. Use a hostname, IP, host:port or ws:// URL.` · `Invalid port. Expected a number between 1 and 65535.` | inchangés |
| Details hint | `Read-only: these values come from the server handshake.` | |
| Logs de connexion | `Connecting to the Rovue server…` · `Connected to the Rovue server` · `Connect to start syncing` | Output ; niveaux `info` / `success` ; aucune ligne de retry (il n'y a plus d'état offline) |
| Logs de phase | `Unknown one-shot action '<x>'` · `Unknown one-shot phase '<x>' (<action>)` | avertissements, jamais bloquants |
| DiffModal subtitle | `Keep Studio writes Studio over disk; Keep Disk writes disk over Studio.` | remplace la consigne répétée dans chaque bouton |
| DiffModal buttons | `Cancel`, `Keep Studio`, `Keep Disk` | libellés raccourcis |

Les libellés des champs utilisent les **mêmes chaînes de données** qu'avant
(`data.name`, `data.version`, `data.syncMode`, `data.priority`, `data.placeId`, `data.syncRoots`,
`data.protocolVersion`) : aucun champ n'est renommé côté protocole.

## 11. Décision

**Direction B révisée**, telle qu'écrite dans `plugin/src/UI/Panel/init.luau`.

Ce qui a motivé le choix, et qui vaut d'être rejoué si le panneau évoluera :

- la **carte unique** en haut donne la réponse (« connecté ? quoi faire ? ») en un regard, sans
  qu'aucune information concurrente ne lutte avec elle ;
- le bas a été **réduit puis rangé**, pas simplement déplacé : trois lignes de registre au lieu de sept
  paragraphes, et surtout plus rien qui répète ce que les boutons disent déjà ;
- la vue Réglages **draine la configuration** vers un écran qui lui appartient, ce qui supprime
  définitivement le problème historique « le formulaire pousse les boutons hors de l'écran » ;
- le rouage est **un seul bouton** pour tout un écran de réglages : moins de chrome qu'une section
  repliable avec un libellé et un chevron ;
- Push et Pull **ne sont jamais morts** : un bouton grisé hors session n'apprend rien à l'utilisateur et
  ne coûte rien à retirer.

Les deux greffons qui restent sur l'étagère : le **bandeau d'onglets** de C, si le dock gagne un vrai
troisième panneau (journal d'activité, historique), et une **info-bulle** pour les valeurs tronquées
si un jour quelqu'un la signale.

---

## 12. Risques, éléments non vérifiés, hors périmètre

### Risques ouverts

1. **Le rouage peut ne pas se lire à 24 px.** C'est toujours le risque n°1 du nouveau design, mais il a
   changé de nature : il ne porte plus sur une silhouette tracée à la main, il porte sur
   l'**emplacement**. Les ids sont tous à 0, donc `rbxassetid://0` ne rend rien — ce que l'on voit est la
   plaque blanche du placeholder, et **ni elle ni la plomberie des assets n'ont été vues dans Studio**
   (la maquette SVG n'est qu'une *intention* : elle montre un Lucide `settings`, pas ce qui sera
   affiché). Si la vraie icône ne se lit pas une fois les ids posés, deux options : grossir l'icône
   à 28 px, ou revenir au couple « libellé + chevron » de la section repliable.
2. **Texte net — ne pas réintroduire de `CanvasGroup`.** Le flou observé en run venait des vues
   (`CanvasGroup` = texture rasterisée, réduite quand la qualité graphique baisse). Les vues sont des
   `Frame` : garder cette propriété. Le chrome Studio (Qt) et le contenu du plugin (moteur) rendent
   différemment de toute façon ; l'écart acceptable est celui du hinting, pas celui d'une texture.
3. **Métriques de `Builder Sans` plus larges** que Source Sans : re-contrôler les troncatures à 300 px
   après bascule. **Et surtout « Waiting… » / « Pushing… » / « Pulling… » dans les 68 px de
   `ACTION_BUTTON_WIDTH`** — c'est la seule largeur figée pour du texte long dans tout le dock.
   La maquette HTML les fait tenir avec Segoe UI ; Builder Sans peut être un cran plus large.
4. **Hex sombres de confiance moyenne.** Le repli `FALLBACK` de `Theme` reprend ces mêmes valeurs ;
   si elles sont fausses, le mode dégradé le sera aussi (le mode nominal, lui, est exact puisqu'il
   passe par `GetColor`).
5. **Thème clair** : aucun hex clair n'existe dans le dépôt. À vérifier sur place.
6. **`ErrorText` à 11 px sur `MainBackground`** : contraste probablement juste. Mesurer.
7. **Aucun rendu possible ici** : je ne peux pas lancer Studio, donc rien de ce qui précède n'est
   prouvé à l'œil. Le HTML de `docs/design/rovue-dock-directions.html` a été rendu dans un navigateur
   (Edge headless) pour contrôler la géométrie des maquettes — ce qui prouve la mise en page du
   document, **pas** le rendu du plugin.
8. **Fondu croisé pendant un changement de thème** : `Theme.refresh()` repeint pendant que la vue
   cible peut être encore en `GroupTransparency = 1`. Sans conséquence connue, mais non testé.
9. **`Instances = ~150` pour le dock** (deux vues toujours vivantes). Au-dessus du budget de 120 que
   s'était fixé la spec initiale : arbitrage assumé pour ne jamais perdre une saisie en cours de
   frappe.
10. **Pas d'info-bulle** sur les valeurs tronquées, et **pas de libellé textuel** sur le bouton icône :
    un lecteur d'écran n'y verra qu'un bouton vide (seul le `Name` de l'instance est disponible).
    Contrainte résolue : l'icône est un asset sans texte, et il n'existe pas d'infrastructure de
    tooltip simple dans les plugins.
11. **« Toujours activé » sans orchestration.** `Panel` expose `setActionState` et sait dessiner les
    trois phases, mais `Main` ne les appelle pas encore : les gestionnaires `pushToStudio` /
    `pullToDisk` envoient la requête immédiatement, et les boutons de la barre d'outils journalisent
    encore « Not connected: press Connect before pushing. » **Tant que ce n'est pas branché, le
    panneau promet un comportement qu'il n'a pas.** C'est le seul écart fonctionnel connu entre ce
    document et le code.
12. **Dérive de la maquette « variante claire ».** La section 05 du HTML montre encore la version
    *antérieure* de la direction B (7 champs + réglages repliés) ; elle n'a pas été reprise, faute de
    valeurs `GetColor` claires vérifiées. À refaire quand le thème clair aura été relevé sur place.

### Hors périmètre de cette implémentation

- Le **bandeau d'erreur** `InfoBarWarningBackground` : il demanderait de brancher `panel:setError`
  depuis `Main`, donc de toucher un module hors périmètre. Les deux abandons de session restent
  uniquement dans Output, exactement comme avant.
- L'**orchestration du one-shot** (connecter → transférer → déconnecter, avec `setActionState` sur
  le clic et sur l'ACK) : c'est du code `Main`, pas du panneau. Le panneau est prêt à l'afficher.
- Les **info-bulles** et le token `Tooltip` (membre 3, il existe).
- Une **réécriture fonctionnelle** de `DiffModal` : seule la géométrie a été reprise.

---

## 13. Relecture

Ouvrir `docs/design/rovue-dock-directions.html` dans un navigateur (aucune dépendance externe,
aucun asset, aucune police distante : toutes les icônes sont des SVG Lucide en ligne). La section
**02 — Direction B · Ledger (révisée)** correspond à ce qui est écrit dans le code, y compris les
phases de transfert et les deux vues ; les sections 01 et 03 sont conservées comme pistes non
implémentées, et la 05 comme variante claire (encore pré-révision, voir risque 12).

Les maquettes ne portent **aucune pastille numérotée** : les repères circulaires bleus ont été retirés
avec la colonne `#` des tableaux de décisions, parce qu'un chiffre ne renvoie plus nulle part. Les
raisons de chaque choix se lisent dans le tableau qui suit chaque série de vignettes, pas dans une
annotation posée sur l'image.

Questions ouvertes :

1. **Le rouage est-il lisible à 24 px ?** À vérifier en premier : c'est le seul élément réellement
   nouveau de l'interface.
2. **Builder Sans ou Source Sans ?** Comparer dans Studio, corriger `Components.FONT` si besoin —
   en vérifiant au passage que « Waiting… » tient dans 68 px.
3. **Le vide en bas de la vue principale est-il acceptable ?** C'est un choix assumé, mais c'est le
   point sur lequel un retour est le plus probable.
4. **Faut-il remettre les trois champs de diagnostic dans la vue principale** sous une forme repliable,
   ou les laisser dans les réglages ?
5. **Qui branche le one-shot ?** Tant que `Main` n'appelle pas `setActionState`, Push et Pull
   « toujours activés » sont une promesse non tenue (risque 11).
