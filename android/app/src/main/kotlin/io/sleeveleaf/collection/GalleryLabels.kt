package io.sleeveleaf.collection

import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import io.sleeveleaf.scanner.R
import io.sleeveleaf.scanner.languageLabel

internal fun Facet.label() = when (this) {
    Facet.UNIVERSE -> R.string.gallery_universe
    Facet.SET -> R.string.collection_set
    Facet.LANGUAGE -> R.string.language
    Facet.TYPE -> R.string.gallery_type
    Facet.RARITY -> R.string.gallery_rarity
    Facet.COLOR -> R.string.gallery_color
    Facet.FACTION -> R.string.gallery_faction
    Facet.YEAR -> R.string.gallery_year
    Facet.ARTIST -> R.string.gallery_artist
}

internal fun CardOrder.label() = when (this) {
    CardOrder.RECENT -> R.string.sort_recent
    CardOrder.OLDEST -> R.string.gallery_oldest
    CardOrder.NUMBER -> R.string.sort_number
    CardOrder.NAME -> R.string.sort_name
    CardOrder.YEAR_DESC -> R.string.sort_year_desc
    CardOrder.YEAR_ASC -> R.string.sort_year_asc
    CardOrder.MOST -> R.string.sort_quantity_desc
    CardOrder.FEWEST -> R.string.sort_quantity_asc
    CardOrder.PRICE_ASC -> R.string.price_ascending
    CardOrder.PRICE_DESC -> R.string.price_descending
}

internal fun SetOrder.label() = when (this) {
    SetOrder.NAME -> R.string.sets_sort_name
    SetOrder.YEAR_DESC -> R.string.sort_year_desc
    SetOrder.YEAR_ASC -> R.string.sort_year_asc
    SetOrder.MOST_COMPLETE -> R.string.sets_sort_most_complete
    SetOrder.LEAST_COMPLETE -> R.string.sets_sort_least_complete
}

private val labels = mapOf(
    Facet.UNIVERSE to mapOf(
        "assassins_creed" to R.string.universe_assassins_creed,
        "avatar" to R.string.universe_avatar,
        "doctor_who" to R.string.universe_doctor_who,
        "dungeons_and_dragons" to R.string.universe_dungeons_and_dragons,
        "fallout" to R.string.universe_fallout,
        "final_fantasy" to R.string.universe_final_fantasy,
        "godzilla" to R.string.universe_godzilla,
        "jurassic_world" to R.string.universe_jurassic_world,
        "marvel" to R.string.universe_marvel,
        "middle_earth" to R.string.universe_middle_earth,
        "star_trek" to R.string.universe_star_trek,
        "stranger_things" to R.string.universe_stranger_things,
        "transformers" to R.string.universe_transformers,
        "teenage_mutant_ninja_turtles" to R.string.universe_turtles,
        "warhammer40000" to R.string.universe_warhammer_40000,
        "magic" to R.string.filter_magic_universe,
        "crossovers" to R.string.filter_crossover_universes,
        "unknown" to R.string.filter_unknown_universe
    ),
    Facet.TYPE to mapOf(
        "artifact" to R.string.type_artifact,
        "battle" to R.string.type_battle,
        "conspiracy" to R.string.type_conspiracy,
        "creature" to R.string.type_creature,
        "dungeon" to R.string.type_dungeon,
        "enchantment" to R.string.type_enchantment,
        "instant" to R.string.type_instant,
        "kindred" to R.string.type_kindred,
        "land" to R.string.type_land,
        "phenomenon" to R.string.type_phenomenon,
        "plane" to R.string.type_plane,
        "planeswalker" to R.string.type_planeswalker,
        "scheme" to R.string.type_scheme,
        "sorcery" to R.string.type_sorcery,
        "vanguard" to R.string.type_vanguard,
        "unknown" to R.string.summary_unknown_type,
        "spells" to R.string.summary_spells
    ),
    Facet.RARITY to mapOf(
        "common" to R.string.rarity_common,
        "uncommon" to R.string.rarity_uncommon,
        "rare" to R.string.rarity_rare,
        "mythic" to R.string.rarity_mythic,
        "special" to R.string.rarity_special,
        "bonus" to R.string.rarity_bonus,
        "unknown" to R.string.summary_unknown_rarity,
        "token" to R.string.filter_tokens
    ),
    Facet.COLOR to mapOf(
        "white" to R.string.color_white,
        "blue" to R.string.color_blue,
        "black" to R.string.color_black,
        "red" to R.string.color_red,
        "green" to R.string.color_green,
        "multicolor" to R.string.color_multicolor,
        "colorless" to R.string.color_colorless,
        "unknown" to R.string.summary_unknown_color
    )
)

@Composable
internal fun Facet.display(value: String): String = when {
    this == Facet.LANGUAGE -> languageLabel(value)
    this == Facet.SET -> value.uppercase()
    this == Facet.FACTION && value.isEmpty() -> stringResource(R.string.filter_no_faction)
    else -> labels[this]?.get(value)?.let { stringResource(it) } ?: value
}
