package com.takitanilabs.battlecruiser.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import com.takitanilabs.battlecruiser.R

enum class ThemeScheme(val id: String, val label: String) {
    System("system", "System"),
    Light("light", "Light"),
    Dark("dark", "Dark"),
    Dracula("dracula", "Dracula"),
    Monokai("monokai", "Monokai"),
    Nord("nord", "Nord");

    companion object {
        fun fromId(id: String?): ThemeScheme =
            entries.firstOrNull { it.id == id } ?: System
    }
}

@Immutable
data class ProjectTint(val ink: Color, val ground: Color)

/**
 * Exact Battlecruiser palette matching `crates/bc-ui/src/theme.rs` and `theme/scheme.rs`.
 * Every foreground/background pair maintains WCAG AA >= 4.5:1 contrast.
 */
@Immutable
data class BattlecruiserPalette(
    val isDark: Boolean,
    val sidebar: Color,
    val display: Color,
    val well: Color,
    val link: Color,
    val name: Color,
    val strong: Color,
    val title: Color,
    val point: Color,
    val sort: Color,
    val option: Color,
    val mine: Color,
    val panel: Color,
    val raised: Color,
    val fill: Color,
    val selected: Color,
    val line: Color,
    val edge: Color,
    val text: Color,
    val text2: Color,
    val text3: Color,
    val focus: Color,
    val primary: Color,
    val primaryPress: Color,
    val onPrimary: Color,
    val ask: Color,
    val working: Color,
    val background: Color,
    val done: Color,
    val limit: Color,
    val fault: Color,
    val faultGround: Color,
    val add: Color,
    val addGround: Color,
    val addWord: Color,
    val del: Color,
    val delGround: Color,
    val delWord: Color,
    val found: Color,
    val foundHere: Color,
    val projects: List<ProjectTint>,
) {
    fun projectTint(projectId: Long): ProjectTint {
        val index = ((projectId.mod(projects.size)) + projects.size) % projects.size
        return projects[index]
    }

    fun agentTint(engine: String): Color = when (engine.lowercase()) {
        "claude" -> strong
        "codex" -> point
        "gemini" -> link
        "antigravity" -> title
        "kimi" -> working
        "grok" -> text2
        "opencode" -> name
        "muse" -> option
        else -> text2
    }

    fun toMaterialColorScheme(): ColorScheme = if (isDark) {
        darkColorScheme(
            primary = primary,
            onPrimary = onPrimary,
            primaryContainer = selected,
            onPrimaryContainer = text,
            secondary = working,
            onSecondary = onPrimary,
            secondaryContainer = panel,
            onSecondaryContainer = text,
            tertiary = title,
            onTertiary = onPrimary,
            background = sidebar,
            onBackground = text,
            surface = display,
            onSurface = text,
            surfaceVariant = panel,
            onSurfaceVariant = text2,
            surfaceContainerLowest = sidebar,
            surfaceContainerLow = well,
            surfaceContainer = display,
            surfaceContainerHigh = panel,
            surfaceContainerHighest = fill,
            outline = edge,
            outlineVariant = line,
            error = fault,
            onError = onPrimary,
            errorContainer = faultGround,
            onErrorContainer = fault,
        )
    } else {
        lightColorScheme(
            primary = primary,
            onPrimary = onPrimary,
            primaryContainer = selected,
            onPrimaryContainer = text,
            secondary = working,
            onSecondary = onPrimary,
            secondaryContainer = panel,
            onSecondaryContainer = text,
            tertiary = title,
            onTertiary = onPrimary,
            background = sidebar,
            onBackground = text,
            surface = display,
            onSurface = text,
            surfaceVariant = panel,
            onSurfaceVariant = text2,
            surfaceContainerLowest = display,
            surfaceContainerLow = sidebar,
            surfaceContainer = well,
            surfaceContainerHigh = panel,
            surfaceContainerHighest = fill,
            outline = edge,
            outlineVariant = line,
            error = fault,
            onError = onPrimary,
            errorContainer = faultGround,
            onErrorContainer = fault,
        )
    }
}

private fun Color.blendOver(base: Color, alpha: Float): Color =
    this.copy(alpha = alpha).compositeOver(base)

val LightPalette = BattlecruiserPalette(
    isDark = false,
    sidebar = Color(0xFFF8F8F8),
    display = Color(0xFFFFFFFF),
    well = Color(0xFFF6F6F6),
    link = Color(0xFF1550B8),
    name = Color(0xFF2C651D),
    strong = Color(0xFF8F3F0C),
    title = Color(0xFF6A3BB0),
    point = Color(0xFF0A635B),
    sort = Color(0xFF6A5200),
    option = Color(0xFF9C3056),
    mine = Color(0xFFE8F0FF),
    panel = Color(0xFFEEEEEE),
    raised = Color(0xFFFFFFFF),
    fill = Color(0xFFE6E6E6),
    selected = Color(0xFFE2EDFF),
    line = Color(0xFFDEDEDE),
    edge = Color(0xFF808080),
    text = Color(0xFF191919),
    text2 = Color(0xFF505050),
    text3 = Color(0xFF5C5C5C),
    focus = Color(0xFF185CD5),
    primary = Color(0xFF205FD7),
    primaryPress = Color(0xFF1A4EB0),
    onPrimary = Color(0xFFFFFFFF),
    ask = Color(0xFF885100),
    working = Color(0xFF0B6280),
    background = Color(0xFF5C5C5C),
    done = Color(0xFF076945),
    limit = Color(0xFF6741A6),
    fault = Color(0xFFAE2927),
    faultGround = Color(0xFFFFEDEC),
    add = Color(0xFF076945),
    addGround = Color(0xFFE1F6EB),
    addWord = Color(0xFFB7E9CD),
    del = Color(0xFFAE2927),
    delGround = Color(0xFFFFEDEC),
    delWord = Color(0xFFFFC9C6),
    found = Color(0xFFFFDD55),
    foundHere = Color(0xFFFFB84D),
    projects = listOf(
        ProjectTint(Color(0xFF225179), Color(0xFFDBEEFF)),
        ProjectTint(Color(0xFF385C2C), Color(0xFFE0F3DA)),
        ProjectTint(Color(0xFF7B3C17), Color(0xFFFFE7D9)),
        ProjectTint(Color(0xFF604294), Color(0xFFEEE6FF)),
        ProjectTint(Color(0xFF11615D), Color(0xFFD5F4F0)),
        ProjectTint(Color(0xFF8A3459), Color(0xFFFFE4EF)),
        ProjectTint(Color(0xFF675517), Color(0xFFF8F0CE)),
        ProjectTint(Color(0xFF414F61), Color(0xFFE3E9F0)),
    ),
)

val DarkPalette = BattlecruiserPalette(
    isDark = true,
    sidebar = Color(0xFF08090D),
    display = Color(0xFF0D0E13),
    well = Color(0xFF14161D),
    link = Color(0xFF7AA2F7),
    name = Color(0xFFA3D78F),
    strong = Color(0xFFFFBE98),
    title = Color(0xFFC8A9FF),
    point = Color(0xFF6FD3C3),
    sort = Color(0xFFE8CF85),
    option = Color(0xFFEAA4CF),
    mine = Color(0xFF15203C),
    panel = Color(0xFF1A1C25),
    raised = Color(0xFF1A1C25),
    fill = Color(0xFF252833),
    selected = Color(0xFF1A2645),
    line = Color(0xFF292C37),
    edge = Color(0xFF7D8296),
    text = Color(0xFFDDE2F1),
    text2 = Color(0xFFAEB5CA),
    text3 = Color(0xFF9CA3B9),
    focus = Color(0xFF7AA2F7),
    primary = Color(0xFF3A70E2),
    primaryPress = Color(0xFF2B59BD),
    onPrimary = Color(0xFFFFFFFF),
    ask = Color(0xFFF1BD61),
    working = Color(0xFF7DCFFF),
    background = Color(0xFF9CA3B9),
    done = Color(0xFF70D7AC),
    limit = Color(0xFFC6AFFF),
    fault = Color(0xFFFF908B),
    faultGround = Color(0xFF301B25),
    add = Color(0xFF70D7AC),
    addGround = Color(0xFF0F2A24),
    addWord = Color(0xFF163F37),
    del = Color(0xFFFF908B),
    delGround = Color(0xFF351C26),
    delWord = Color(0xFF552338),
    found = Color(0xFF443912),
    foundHere = Color(0xFF7A4A08),
    projects = listOf(
        ProjectTint(Color(0xFF99CEFA), Color(0xFF203347)),
        ProjectTint(Color(0xFFAEDCAA), Color(0xFF253826)),
        ProjectTint(Color(0xFFF3B694), Color(0xFF422C21)),
        ProjectTint(Color(0xFFD3BBFD), Color(0xFF342B47)),
        ProjectTint(Color(0xFF8EDBD4), Color(0xFF193937)),
        ProjectTint(Color(0xFFF2B6CC), Color(0xFF412634)),
        ProjectTint(Color(0xFFE0CE88), Color(0xFF393522)),
        ProjectTint(Color(0xFFC0CCDA), Color(0xFF2C333B)),
    ),
)

private fun customDarkPalette(
    sidebar: Color,
    display: Color,
    well: Color,
    panel: Color,
    fill: Color,
    selected: Color,
    line: Color,
    edge: Color,
    text: Color,
    text2: Color,
    text3: Color,
    blue: Color,
    green: Color,
    gold: Color,
    orange: Color,
    purple: Color,
    cyan: Color,
    pink: Color,
    link: Color,
    name: Color,
    strong: Color,
    title: Color,
    point: Color,
    sort: Color,
    option: Color,
    mine: Color,
    primary: Color,
    primaryPress: Color,
    onPrimary: Color,
    ask: Color,
    working: Color,
    done: Color,
    limit: Color,
    fault: Color,
    found: Color,
    foundHere: Color,
): BattlecruiserPalette = BattlecruiserPalette(
    isDark = true,
    sidebar = sidebar,
    display = display,
    well = well,
    link = link,
    name = name,
    strong = strong,
    title = title,
    point = point,
    sort = sort,
    option = option,
    mine = mine,
    panel = panel,
    raised = panel,
    fill = fill,
    selected = selected,
    line = line,
    edge = edge,
    text = text,
    text2 = text2,
    text3 = text3,
    focus = primary,
    primary = primary,
    primaryPress = primaryPress,
    onPrimary = onPrimary,
    ask = ask,
    working = working,
    background = text3,
    done = done,
    limit = limit,
    fault = fault,
    faultGround = fault.blendOver(sidebar, 0.12f),
    add = done,
    addGround = done.blendOver(sidebar, 0.12f),
    addWord = done.blendOver(sidebar, 0.19f),
    del = fault,
    delGround = fault.blendOver(sidebar, 0.12f),
    delWord = fault.blendOver(sidebar, 0.22f),
    found = found,
    foundHere = foundHere,
    projects = listOf(blue, green, orange, purple, cyan, pink, gold, text2)
        .map { ink -> ProjectTint(ink, ink.blendOver(sidebar, 0.15f)) },
)

val DraculaPalette = customDarkPalette(
    sidebar = Color(0xFF21222C),
    display = Color(0xFF282A36),
    well = Color(0xFF22232E),
    panel = Color(0xFF2F3140),
    fill = Color(0xFF373949),
    selected = Color(0xFF413954),
    line = Color(0xFF46495E),
    edge = Color(0xFF9196B1),
    text = Color(0xFFF8F8F2),
    text2 = Color(0xFFDAD9EB),
    text3 = Color(0xFFB4BAD1),
    blue = Color(0xFFA5BEFF),
    green = Color(0xFF50FA7B),
    gold = Color(0xFFF1FA8C),
    orange = Color(0xFFFFB86C),
    purple = Color(0xFFC9A6FF),
    cyan = Color(0xFF8BE9FD),
    pink = Color(0xFFFF95D2),
    link = Color(0xFFC9A6FF),
    name = Color(0xFFF1FA8C),
    strong = Color(0xFFFFB86C),
    title = Color(0xFFFF95D2),
    point = Color(0xFF50FA7B),
    sort = Color(0xFF8BE9FD),
    option = Color(0xFFA5BEFF),
    mine = Color(0xFF39314D),
    primary = Color(0xFFBD93F9),
    primaryPress = Color(0xFFAD82E6),
    onPrimary = Color(0xFF191322),
    ask = Color(0xFFFFB86C),
    working = Color(0xFF8BE9FD),
    done = Color(0xFF50FA7B),
    limit = Color(0xFFFF95D2),
    fault = Color(0xFFFF9494),
    found = Color(0xFF544522),
    foundHere = Color(0xFF865320),
)

val MonokaiPalette = customDarkPalette(
    sidebar = Color(0xFF1E1F1A),
    display = Color(0xFF272822),
    well = Color(0xFF20211C),
    panel = Color(0xFF30312A),
    fill = Color(0xFF393A32),
    selected = Color(0xFF39442A),
    line = Color(0xFF484940),
    edge = Color(0xFF959589),
    text = Color(0xFFF8F8F2),
    text2 = Color(0xFFDDDCD1),
    text3 = Color(0xFFBDBBAC),
    blue = Color(0xFF9FBDFF),
    green = Color(0xFFA6E22E),
    gold = Color(0xFFE6DB74),
    orange = Color(0xFFFFAF51),
    purple = Color(0xFFC6A6FF),
    cyan = Color(0xFF66D9EF),
    pink = Color(0xFFFF96BF),
    link = Color(0xFFA6E22E),
    name = Color(0xFFE6DB74),
    strong = Color(0xFFC6A6FF),
    title = Color(0xFFFF96BF),
    point = Color(0xFFFFAF51),
    sort = Color(0xFF66D9EF),
    option = Color(0xFF9FBDFF),
    mine = Color(0xFF333C26),
    primary = Color(0xFFA6E22E),
    primaryPress = Color(0xFF95CA2A),
    onPrimary = Color(0xFF19200E),
    ask = Color(0xFFFFAF51),
    working = Color(0xFF66D9EF),
    done = Color(0xFF71E8A6),
    limit = Color(0xFFC6A6FF),
    fault = Color(0xFFFF9887),
    found = Color(0xFF514621),
    foundHere = Color(0xFF80531D),
)

val NordPalette = customDarkPalette(
    sidebar = Color(0xFF242933),
    display = Color(0xFF2E3440),
    well = Color(0xFF272D38),
    panel = Color(0xFF343B49),
    fill = Color(0xFF3B4252),
    selected = Color(0xFF364757),
    line = Color(0xFF485367),
    edge = Color(0xFF99A4B8),
    text = Color(0xFFECEFF4),
    text2 = Color(0xFFD8DEE9),
    text3 = Color(0xFFC2C9D5),
    blue = Color(0xFFA2C1EF),
    green = Color(0xFFB1CF97),
    gold = Color(0xFFEBCB8B),
    orange = Color(0xFFF4AC8B),
    purple = Color(0xFFC8B3FA),
    cyan = Color(0xFF88CBDC),
    pink = Color(0xFFE2AFD5),
    link = Color(0xFF88CBDC),
    name = Color(0xFFB1CF97),
    strong = Color(0xFFF4AC8B),
    title = Color(0xFFA2C1EF),
    point = Color(0xFF8FCEBC),
    sort = Color(0xFFEBCB8B),
    option = Color(0xFFE2AFD5),
    mine = Color(0xFF303F50),
    primary = Color(0xFF88C0D0),
    primaryPress = Color(0xFF79AFC1),
    onPrimary = Color(0xFF19202D),
    ask = Color(0xFFEBCB8B),
    working = Color(0xFFA2C1EF),
    done = Color(0xFFB1CF97),
    limit = Color(0xFFE2AFD5),
    fault = Color(0xFFFFA3A9),
    found = Color(0xFF564A34),
    foundHere = Color(0xFF815727),
)

fun paletteFor(scheme: ThemeScheme, systemDark: Boolean): BattlecruiserPalette = when (scheme) {
    ThemeScheme.System -> if (systemDark) DarkPalette else LightPalette
    ThemeScheme.Light -> LightPalette
    ThemeScheme.Dark -> DarkPalette
    ThemeScheme.Dracula -> DraculaPalette
    ThemeScheme.Monokai -> MonokaiPalette
    ThemeScheme.Nord -> NordPalette
}

val InterFontFamily = FontFamily(
    Font(R.font.inter_regular, FontWeight.Normal, FontStyle.Normal),
    Font(R.font.inter_italic, FontWeight.Normal, FontStyle.Italic),
    Font(R.font.inter_medium, FontWeight.Medium, FontStyle.Normal),
    Font(R.font.inter_semibold, FontWeight.SemiBold, FontStyle.Normal),
    Font(R.font.inter_semibold, FontWeight.Bold, FontStyle.Normal),
)

val JetBrainsMonoFontFamily = FontFamily(
    Font(R.font.jetbrains_mono_regular, FontWeight.Normal, FontStyle.Normal),
    Font(R.font.jetbrains_mono_italic, FontWeight.Normal, FontStyle.Italic),
    Font(R.font.jetbrains_mono_bold, FontWeight.Medium, FontStyle.Normal),
    Font(R.font.jetbrains_mono_bold, FontWeight.SemiBold, FontStyle.Normal),
    Font(R.font.jetbrains_mono_bold, FontWeight.Bold, FontStyle.Normal),
)

fun battlecruiserTypography(proseSp: Int = 15): Typography {
    val scale = proseSp / 15f
    return Typography(
        headlineMedium = TextStyle(
            fontFamily = InterFontFamily,
            fontWeight = FontWeight.SemiBold,
            fontSize = (22f * scale).sp,
            lineHeight = (30f * scale).sp,
        ),
        titleLarge = TextStyle(
            fontFamily = InterFontFamily,
            fontWeight = FontWeight.SemiBold,
            fontSize = 18.sp,
            lineHeight = 24.sp,
        ),
        titleMedium = TextStyle(
            fontFamily = InterFontFamily,
            fontWeight = FontWeight.SemiBold,
            fontSize = 16.sp,
            lineHeight = 22.sp,
        ),
        titleSmall = TextStyle(
            fontFamily = InterFontFamily,
            fontWeight = FontWeight.Medium,
            fontSize = 14.sp,
            lineHeight = 20.sp,
        ),
        bodyLarge = TextStyle(
            fontFamily = InterFontFamily,
            fontWeight = FontWeight.Normal,
            fontSize = proseSp.sp,
            lineHeight = (proseSp * 1.52f).sp,
        ),
        bodyMedium = TextStyle(
            fontFamily = InterFontFamily,
            fontWeight = FontWeight.Normal,
            fontSize = 14.sp,
            lineHeight = 20.sp,
        ),
        bodySmall = TextStyle(
            fontFamily = InterFontFamily,
            fontWeight = FontWeight.Normal,
            fontSize = 13.sp,
            lineHeight = 18.sp,
        ),
        labelLarge = TextStyle(
            fontFamily = InterFontFamily,
            fontWeight = FontWeight.Medium,
            fontSize = 14.sp,
            lineHeight = 20.sp,
        ),
        labelMedium = TextStyle(
            fontFamily = InterFontFamily,
            fontWeight = FontWeight.Medium,
            fontSize = 12.sp,
            lineHeight = 16.sp,
        ),
        labelSmall = TextStyle(
            fontFamily = InterFontFamily,
            fontWeight = FontWeight.Medium,
            fontSize = 11.sp,
            lineHeight = 14.sp,
        ),
    )
}

val LocalBattlecruiserPalette = staticCompositionLocalOf { DarkPalette }
val LocalProseSizeSp = staticCompositionLocalOf { 15 }

object BattlecruiserTheme {
    val palette: BattlecruiserPalette
        @Composable
        @ReadOnlyComposable
        get() = LocalBattlecruiserPalette.current

    val proseSp: Int
        @Composable
        @ReadOnlyComposable
        get() = LocalProseSizeSp.current
}

@Composable
fun BattlecruiserTheme(
    scheme: ThemeScheme = ThemeScheme.System,
    proseSp: Int = 15,
    content: @Composable () -> Unit,
) {
    val systemDark = isSystemInDarkTheme()
    val palette = paletteFor(scheme, systemDark)
    CompositionLocalProvider(
        LocalBattlecruiserPalette provides palette,
        LocalProseSizeSp provides proseSp,
    ) {
        MaterialTheme(
            colorScheme = palette.toMaterialColorScheme(),
            typography = battlecruiserTypography(proseSp),
            content = content,
        )
    }
}
