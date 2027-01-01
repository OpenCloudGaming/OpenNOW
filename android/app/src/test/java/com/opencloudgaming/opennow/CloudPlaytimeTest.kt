package com.opencloudgaming.opennow

import org.junit.Assert.*
import org.junit.Test

class CloudPlaytimeTest {
    private val paid = OpenNowUiState(
        authSession = AuthSession(defaultProvider(), AuthTokens("token", expiresAt = 1), AuthUser("id", "Player", membershipTier = "ULTIMATE")),
        subscriptionInfo = SubscriptionInfo(membershipTier = "ULTIMATE", totalHours = 100.0, remainingHours = 1.0),
    )

    @Test fun usesActualGfnQuotaAndPreservesExhaustion() {
        val sub = checkNotNull(paid.subscriptionInfo)
        fun label(subscription: SubscriptionInfo) =
            (paid.copy(subscriptionInfo = subscription).cloudPlaytime() as CloudPlaytime.Metered).label()
        assertEquals("1h/100h", label(sub))
        assertEquals("0h/115h", label(sub.copy(totalHours = 115.0, remainingHours = 0.0)))
        assertEquals("0.5h/100h", label(sub.copy(remainingHours = 0.5)))
        assertEquals(CloudPlaytime.Unlimited, paid.copy(subscriptionInfo = sub.copy(isUnlimited = true)).cloudPlaytime())
        assertNull(paid.copy(subscriptionInfo = SubscriptionInfo("FREE", isUnlimited = true)).cloudPlaytime())
        assertNull(paid.copy(subscriptionInfo = null).cloudPlaytime())
        assertNull(paid.copy(authSession = null).cloudPlaytime())
    }

    @Test fun omittedGfnRemainingIsNotAnExhaustedPlan() {
        val partial = GfnSubscriptionRepository().parseSubscriptionResponse(
            """{"membershipTier":"ULTIMATE","totalTimeInMinutes":6000}""",
        )
        assertNull(paid.copy(subscriptionInfo = partial).cloudPlaytime())
    }

    @Test fun gfnSearchAndLauncherFiltersCannotHideAnXboxLibrary() {
        val base = paid.copy(libraryFilterIds = listOf("library_store:STEAM"), librarySearch = "another game")
        val xbox = PartnerPresentation(
            active = true, account = SavedAccount("id", "Xbox", providerCode = XBOX_PROVIDER_CODE),
            library = listOf(GameInfo(id = "xbox:game", title = "Xbox game")),
        )
        val screen = base.copy(page = AppPage.Library).withPartnerPresentation(xbox)
        assertEquals(xbox.library, spaceUiGames(screen))
        assertEquals("another game", base.librarySearch)
    }

    @Test fun cannotShowAFormerProvidersBalance() {
        val xbox = PartnerPresentation(
            active = true, account = SavedAccount("id", "Xbox", providerCode = XBOX_PROVIDER_CODE),
            cloudPlaytime = CloudPlaytime.Metered(2.0, 30.0),
        )
        assertNull(paid.withPartnerPresentation(xbox.copy(cloudPlaytime = CloudPlaytime.Unlimited)).cloudPlaytime())
        assertNull(paid.withPartnerPresentation(xbox.copy(cloudPlaytime = CloudPlaytime.AdSupported)).cloudPlaytime())
        assertEquals(xbox.cloudPlaytime, paid.withPartnerPresentation(xbox).cloudPlaytime())
        assertNull(paid.withPartnerPresentation(xbox.copy(cloudPlaytime = null)).cloudPlaytime())
        assertNull(paid.withPartnerPresentation(xbox.copy(account = SavedAccount("id", "Boost", providerCode = BOOSTEROID_PROVIDER_CODE))).cloudPlaytime())
    }
}
