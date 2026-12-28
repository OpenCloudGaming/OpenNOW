#!/usr/bin/env python3
"""Compares the catalog code in Rust and in Blood on generated documents, malformed ones included,
and `normalize_title` on every Unicode character.

usage: compare.py [--cases N] [--seed N] [--work DIR]

The Rust half runs in a copy of opennow-core under DIR, with parity.rs added to it.
"""
import argparse
import http
import json
import os
import pathlib
import random
import re
import shutil
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
WORKSPACE = HERE.parents[2]
PRIVATE = {
    "catalog.rs": ["store_panel_projection", "catalog_payload_with_budget"],
    "catalog_actions.rs": ["launch_decision"],
    "store_launch.rs": ["requested_store", "resolved_store_target"],
    "dlss_support.rs": ["loose_title"],
}

SPACES = ["", " ", "\t\n", "\u00a0", "\u2003", "\u3000", "\u0085", "\u200b"]
WORDS = ["Doom", "The Witcher 3", "POK\u00c9MON", "stra\u00dfe", "\u039f\u0394\u039f\u03a3", "\u0130stanbul", "Edition", "Deluxe",
         "Game of the Year", "GOTY", "Director's Cut", "PC", "\u2122", "\u00ae", "&", "\u2161", "\u00bd", "\uff21\uff22", "ncsoft",
         "NCSoft", "\U0001f3ae", "\ufb01ne", "\u33c2", "-", ":", "tm", "Ultimate Edition", "2077", "\u1f88", "\u2100"]
IDS = ["1", "2", "123", "620", "0", "+5", "2147483647", "2147483648", "app-1", "cms-1", "", "\u0661", "x" * 256, "x" * 257,
       "a\u0000b", "a\u0085", "00012", "-3"]
URLS = ["https://img.nvidiagrid.net/apps/a/ZZ/KEY_ART.jpg", "https://img.nvidiagrid.net/apps/a%20b/X.jpg;w=90;h=1;dpr=2;f=webp?l=en#f",
        "HTTPS://IMG.NVIDIAGRID.NET:443/a/../b;x=1;w;f=;q", "https://u:p@img.nvidiagrid.net:8443/a;;w=1", "http://img.nvidiagrid.net",
        "https://img.nvidiagrid.net/a\u00e9 b/\u4e16;w=2;k=\u00e9", "https://img.nvidiagrid.net\\a\\b;w=3", "foo://img.nvidiagrid.net",
        "foo://img.nvidiagrid.net/a;w=1", "https://img.example/a;w=1", "https://img.nvidiagrid.net/;w=1/;h=2", "not a url", "//img.nvidiagrid.net/a",
        "https://img.nvidiagrid.net/%2e%2e/a;w=1", "https://img.nvidiagrid.net/a?x;w=1", "img.nvidiagrid.net/a", "https://img.nvidiagrid.net./a",
        "https://img.nvidiagrid.net/x/a|/../..//%2e%2E/b?a|/../c", "https://img.nvidiagrid.net\\\\c:\\..\\y/..", "foo://img.nvidiagrid.net/a|/../b\\c:/../d"]


class Generator:
    def __init__(self, seed):
        self.random = random.Random(seed)

    def one(self, *choices):
        return self.random.choice(choices)

    def chance(self, p):
        return self.random.random() < p

    def odd(self):
        return self.one(None, True, False, 0, -1, 7, 12.5, 1e20, "", "x", "true", [], {}, [None], ["a", 1], {"name": "n"}, 18446744073709551615)

    def text(self):
        return self.one(*SPACES) + self.one(" ", "", " ").join(self.random.choice(WORDS) for _ in range(self.random.randint(0, 4))) + self.one(*SPACES)

    def url(self):
        text = self.random.choice(URLS)
        if self.chance(0.4):
            at = self.random.randint(0, len(text))
            text = text[:at] + self.one(";", "/", "=", "%", "w=3", "?", "#", " ", "\\", "..", "/../", "a|", "/c:/", "\u00e9", "\t", ";dpr=2;", "[", "|") + text[at:]
        return self.one("", " ") + text

    def pick(self, **fields):
        """An object with some fields missing and some of another type."""
        out = {}
        for name, make in fields.items():
            if self.chance(0.12):
                continue
            out[name] = self.odd() if self.chance(0.05) else make()
        return out

    def many(self, make, most=4):
        return [make() for _ in range(self.random.randint(0, most))]

    def image(self):
        return self.many(self.url, 3) if self.chance(0.4) else self.url()

    def images(self):
        names = ["GAME_BOX_ART", "KEY_IMAGE", "KEY_ART", "HERO_IMAGE", "TV_BANNER", "MARQUEE_HERO_IMAGE", "FEATURE_IMAGE", "SCREENSHOTS"]
        return {name: self.image() for name in names if self.chance(0.4)}

    def feature(self):
        key = self.one("RTX_ENABLED", "HDR_ENABLED", "REFLEX_ENABLED", "SUPPORTED_HDR_VERSION", "IN_GAME_SETTINGS_PERSISTENCE_ENABLED", "X")
        return self.pick(key=lambda: key, value=lambda: self.one("true", "TRUE", True, "false", None, "HDR10"), values=lambda: self.one([], ["HDR"], [""], "x"))

    def details(self):
        tag = self.one("VariantGfnAutoPatchingMetadata", "VariantGfnManualPatchingMetadata", "VariantGfnMaintenanceMetadata", "Else")
        text = lambda: self.one(None, "a", "2026-01-01")
        if self.chance(0.1):
            return [tag, text(), text(), text(), self.one(5, 1.5, None), text()][: self.random.randint(0, 6)]
        return self.pick(__typename=lambda: tag, subType=text, startTime=text, endTime=text, historicalEtaMins=lambda: self.one(1, 12.5, None, -3), etaPredictionType=text)

    def variant(self):
        library = lambda: self.pick(status=lambda: self.one("MANUAL", "PLATFORM_SYNC", "IN_LIBRARY", "NOT_OWNED", "UNKNOWN"), selected=lambda: self.one(True, False),
                                    lastPlayedDate=lambda: self.one(None, "2026-01-01"), playStatus=lambda: self.one("PLAYABLE", "NOT_PLAYABLE", None),
                                    installed=lambda: self.one(True, None), subscription=lambda: self.one("NONE", None, "GAME_PASS"))
        gfn = lambda: self.pick(status=lambda: self.one("AVAILABLE", "PATCHING"), features=lambda: self.one(self.many(self.feature), self.feature()), library=library,
                                stateDetails=self.details, supportedLanguages=lambda: [{"language": "en_US"}])
        variant = self.pick(appStore=lambda: self.one("STEAM", "EPIC", "Xbox"), storeUrl=self.url, supportedControls=lambda: ["GAMEPAD"], gfn=gfn,
                            paymentModels=lambda: [{"__typename": "Paid"}], subscriptions=lambda: ["A"])
        if self.chance(0.96):
            variant["id"] = self.random.choice(IDS[:9] if self.chance(0.9) else IDS)
        return variant

    def app(self):
        names = lambda: self.many(lambda: self.one("Puzzle", {"name": "n"}, {"label": "l"}, {"title": 3, "displayName": "d"}, 4, None))
        app = self.pick(publisherName=self.text, developerName=self.text, genres=names, supportedControls=names, images=self.images, shortDescription=self.text,
                        itemMetadata=lambda: {"campaignIds": ["c"]}, computedValues=lambda: {"paymentModels": []}, library=lambda: {"favorited": self.one(True, False)},
                        gfn=lambda: self.pick(playType=lambda: "X", playabilityState=lambda: "PLAYABLE", catalogSkuStrings=lambda: {"SKU_BASED_TAG": ["t"]},
                                              minimumMembershipTierLabel=lambda: self.one("Premium", " Free ", "free tier", "", "\u00a0Ultimate")))
        app["id"] = self.random.choice(IDS[:9] if self.chance(0.95) else IDS)
        app["title"] = self.random.choice(WORDS) if self.chance(0.9) else self.text()
        app["variants"] = [self.variant() for _ in range(self.random.randint(1, 4))] if self.chance(0.93) else self.one([], None, [{}], [self.variant()] * 129)
        if self.chance(0.03):
            app[self.one("id", "title", "variants", "gfn", "images")] = self.odd()
        return app

    def payload(self, *types):
        item = lambda: self.pick(__typename=lambda: self.one(*types), app=self.app, title=self.text, body=self.text, images=self.images,
                                 action=lambda: self.pick(label=self.text, uri=self.url))
        section = lambda: self.pick(id=lambda: self.one("s", "section-cbc43218-6ad6-4ff3-8538-bc84f90c796c-1"), title=lambda: self.one("GFN Thursday", "gfn thursday", "More", self.text()),
                                    items=lambda: self.many(item, self.one(3, 3, 3, 40)))
        return self.pick(data=lambda: self.pick(panels=lambda: self.many(lambda: self.pick(id=lambda: "p", name=lambda: "MAIN", sections=lambda: self.many(section)))))

    def filters(self):
        document = lambda: self.one('{"a":{"b":["x"]}}', '{"a":{"b":["y"],"c":1}}', '{"a":2}', "[]", "{", '{"a":null}', '{"z":{"z":{"z":{"z":{"z":{"z":{"z":{"z":{"z":{"z":1}}}}}}}}}}', "\u00e9")
        entry = lambda: self.pick(id=lambda: self.one("steam", ""), label=self.text, filters=lambda: self.many(document))
        return self.pick(data=lambda: self.pick(filterGroupDefinitions=lambda: self.many(lambda: self.pick(id=self.text, label=self.text, filters=lambda: self.many(entry)))))

    def game(self):
        variant = lambda: self.pick(id=lambda: self.one("123", "456", "+5", "0", "2147483648", "x"), store=lambda: self.one("STEAM", "steam", "Epic Games Store", "XBOX"),
                                    gfnStatus=lambda: self.one("AVAILABLE", "AVAILABLE", "AVAILABLE", "PATCHING", "SERVER_MAINTENANCE", "UNKNOWN", "GONE"),
                                    stateDetails=lambda: self.one(None, None, None, self.details()), playStatus=lambda: self.one("PLAYABLE", "PLAYABLE", "NOT_PLAYABLE"),
                                    libraryStatus=lambda: self.one("MANUAL", "PLATFORM_SYNC", "MANUAL", "NOT_OWNED", "IN_LIBRARY"), librarySelected=lambda: self.one(True, True, False, None),
                                    subscription=lambda: self.one(None, None, "", "PASS"))
        return self.pick(id=lambda: self.one("app", "app", "app", "other"), variants=lambda: self.many(variant, 3), membershipTierLabel=lambda: self.one(None, "Premium", " FREE"),
                         playabilityState=lambda: self.one("PLAYABLE", "PLAYABLE", "PLAYABLE", "PLAYABLE", "UNKNOWN", "UNPLAYABLE_DUE_TO_UPGRADE", "UNPLAYABLE_DUE_TO_TIME_CAPPED_LIMIT", "NO", None))

    def access(self):
        account = lambda: self.pick(provider=lambda: self.one("STEAM", "STEAM", "EPIC", "XBOX"), isRequired=lambda: self.one(True, False, False, None), isConnected=lambda: self.one(True, False),
                                    supportsLinking=lambda: self.one(True, False), status=lambda: self.one("connected", "expired"),
                                    accountLinkingMetadata=lambda: {"supportedVariantIds": self.one(None, [], ["123"], ["9"])})
        return self.pick(definitions=lambda: {"stores": {"status": self.one("success", "success", "success", "success", "stale")}}, accounts=lambda: self.many(account),
                         subscriptions=lambda: self.one([], [{"id": "PASS"}]))

    def membership(self):
        return self.pick(membershipTier=lambda: self.one("ULTIMATE", "FREE", " ", "Performance"), isGamePlayAllowed=lambda: self.one(True, True, False),
                         storageAddon=lambda: self.one({}, {"type": "P"}, None))

    def dlss(self):
        cell = lambda: self.one("Yes", "yes", "NV, T", "NV, 6X", "NV 17X", "4x", "x", "300X, 3X", "1X 4X", "\u00a0YES ", "Y" * 65, 4, "", "NV\u00e94X", "006X", "6XX")
        columns = ["dlss super resolution", "dlss frame generation", "dlss multi frame generation", "dlss ray reconstruction", "dlaa"]
        row = lambda: self.pick(type=lambda: self.one("Game", "Game", "Game", "Game", "App"), name=lambda: self.one(self.text(), 83, 1.5, -2, 1e20, "n" * 513, None), **{c: cell for c in columns})
        document = self.pick(data=lambda: self.many(row, 6))
        text = json.dumps(document) if self.chance(0.95) else self.one("not json", '{"data":{}}', "[]", json.dumps({"data": [0] * 5001}), json.dumps({"data": [0] * 5000}))
        if self.chance(0.0005):
            text = " " * 4194305
        names = [row.get("name") for row in document["data"] if isinstance(row, dict)] if isinstance(document.get("data"), list) else []
        game = lambda: self.pick(title=lambda: self.one(*[f"{n} {self.one('', 'Edition', 'Deluxe Edition')}" for n in names], self.text()), variants=lambda: [], launchAppId=lambda: self.one(None, "1"),
                                 dlss=lambda: 1)
        nest = game()
        for _ in range(self.random.randint(0, 12)):
            nest = self.one([nest], {"child": nest})
        return {"list": text, "response": {"games": self.many(game), "deep": nest}}

    def answer(self):
        status = self.one(200, 200, 204, 299, 400, 401, 403, 404, 429, 500, 503)
        reason = http.HTTPStatus(status).phrase if status != 299 else ""
        message = lambda: self.one("Syntax error: secret-token Bearer abc https://e.invalid/x a@b.invalid\nnext", "x" * 2000, 7, "caf\u00e9 secret-token", "")
        body = self.one("not json", "", "[]", "\"x\"", "x" * 16385, "\u00e9" * 100) if self.chance(0.2) else self.pick(
            errors=lambda: self.many(lambda: self.pick(message=message), 6), error=lambda: self.one("invalid_grant", "invalid_token", "token_revoked", "other"), data=lambda: {"a": 1.50})
        return {"status": status, "statusText": f"{status} {reason}", "body": body, "token": self.one(None, "", "secret-token"), "budget": self.one(40, 4096, 4194304)}

    def request(self):
        """One service call and what the fake server answers, for the catalog body it sends."""
        id = lambda: self.one("parent-app", "app-1", "caf\u00e9 \"q\"", "a/b?c=d", "\U0001f3ae")
        vpc = self.one("NP-AMS-06", "fixture-vpc", "\u00e9\"vpc")
        library = {"status": "MANUAL", "selected": True}
        app = id()
        game = {"data": {"apps": {"items": [{"id": app, "title": "Fixture", "variants": [{"id": "123", "appStore": "STEAM", "gfn": {"library": library}}]}]}}}
        page = {"limit": self.one(1, 24, 100, 0, 5000), "searchQuery": self.one("", "  ", " doom \u00e9\"", "\u00a0witcher 3")}
        section, field = self.one(("stores", "appStoreDefinitions"), ("genres", "genreDefinitions"), ("subscriptions", "subscriptionDefinitions"))
        mutation, root = self.one(("favorites.add", "addFavoriteApp"), ("favorites.remove", "removeFavoriteApp"), ("ownership.add", "addOwnedVariant"),
                                  ("ownership.remove", "removeOwnedVariant"), ("ownership.select", "selectOwnedVariant"))
        lists = {name: [] for name in ("appStoreDefinitions", "genreDefinitions", "subscriptionDefinitions")}
        call, params, marker = self.one(
            ("game", {"appId": app}, "OpenNowGame"), ("game", {"variantId": self.one("123", "+5", "2147483647", "00012")}, "OpenNowGame"),
            ("library", {k: v for k, v in page.items() if k == "limit"}, "GetLibraryApps"), ("store", page, "sortString"),
            ("presentation", {"section": "panels"}, "GetStorePanels"), ("favorites", {}, "GetGameSection"),
            ("definitions", {}, field), ("languages", {}, "overallGfnSupportedLanguages"), ("store_launch", {}, "OpenNowStoreClientApps"),
            (f"catalog.{mutation}", {"appId": app, "variantId": "123", "confirmedExistingLicense": True}, root))
        routes = [["GET /vpc", 200, {"requestStatus": {"serverId": vpc}}], ["OpenNowGame", 200, game], ["OpenNowDefinitions", 200, {"data": lists}]]
        return {"call": call, "params": params, "marker": marker, "routes": routes, "vpc": vpc, "section": section}

    def scenario(self):
        """A few calls on one fresh service, and routes `[text in the request, status, body]`."""
        main = self.one("app-1", "app-1", "caf\u00e9 \"q\"")
        id = lambda: main if self.chance(0.93) else "app-2"
        def game(status=None):
            app = self.app() if self.chance(0.3) else {"title": "Fixture", "gfn": {"playabilityState": "PLAYABLE", "minimumMembershipTierLabel": self.one("", "Premium")}}
            app["id"] = id()
            app["library"] = {"favorited": self.one(True, False)}
            library = {"status": status or self.one("MANUAL", "PLATFORM_SYNC", "NOT_OWNED"), "selected": self.one(True, True, False), "playStatus": "PLAYABLE"}
            app["variants"] = [{"id": "123", "appStore": "STEAM", "gfn": {"status": self.one("AVAILABLE", "AVAILABLE", "PATCHING"), "library": library}}] + ([self.variant()] if self.chance(0.3) else [])
            return app
        apps = lambda items, info: {"data": {"apps": {"items": items, "pageInfo": info}}}
        exact = lambda: apps([game()] if self.chance(0.95) else [], {})
        info = lambda: self.one({"hasNextPage": True, "endCursor": self.one("next-1", "next-2", "next-3", ""), "totalCount": 9}, {"hasNextPage": False, "totalCount": self.one(1, None)}, {"hasNextPage": False, "totalCount": 2}) if self.chance(0.95) else {}
        page = lambda: apps([game() if self.chance(0.97) else self.app() for _ in range(self.random.randint(0, 4))], info())
        broken = lambda: self.one([200, "not json"], [200, {"errors": [{"message": "refused by fixture"}]}], [503, {}], [403, {"error": "other"}], [404, {}], [400, {}], [400, {}], [401, {}], [200, {"data": None}])
        def route(text, make):
            return [text, *(broken() if self.chance(0.06) else [200, make()])]
        stored = lambda text, make: [text, 400, {}] if self.chance(0.3) else route(text, make)
        definitions = {"data": {
            "filterGroupDefinitions": [{"id": "g", "label": "Group", "filters": [{"id": "steam", "label": "Steam", "filters": ['{"variants":{"appStore":{"in":["STEAM"]}}}', '{"a":{"b":["y"],"c":1}}']}, {"id": "bad", "label": "Bad", "filters": ["{"]}]}],
            "sortOrderDefinitions": [{"id": "last_added", "label": "Last added", "orderBy": "itemMetadata.addedDate:DESC"}, {"id": "odd", "label": "Odd"}]}}
        stores = lambda: {"data": {"appStoreDefinitions": [{"store": "STEAM", "label": "Steam", "features": self.one([], [{"__typename": "AccountGamesSyncing", "supported": True}]),
                                                            "accountLinkingMetadata": {"isRequired": self.one(True, False), "isSupported": True, "supportedVariantIds": self.one([], ["123"], None)}}]}}
        user = lambda: {"data": {"userAccount": {"storesData": self.one([], [{"store": "STEAM", "accountLinkingData": self.one(None, {"displayName": "Player"})}]), "subscriptions": self.one([], [{"id": "GAMEPASS"}])}}}
        membership = lambda: {"membershipTier": self.one("ULTIMATE", "FREE", "PERFORMANCE"), "type": "SUBSCRIPTION", "subType": "UNLIMITED", "totalTimeInMinutes": 600, "remainingTimeInMinutes": 300,
                              "addons": self.one([], [{"type": "STORAGE", "subType": "PERMANENT_STORAGE", "status": "OK", "attributes": [{"key": "TOTAL_STORAGE_SIZE_IN_GB", "textValue": "512"}]}]),
                              "features": {"resolutions": []}, "currentSubscriptionState": {"state": "ACTIVE", "isGamePlayAllowed": self.one(True, True, False)}, "notifications": {}}
        client = {"id": "platform-steam", "title": "Steam", "images": {}, "variants": [{"appStore": "STEAM", "id": self.one("123", "123", "x"), "gfn": {"status": "AVAILABLE"}}], "gfn": {"playType": "PLATFORM_CLIENT"}}
        panels = lambda name: {"data": {"panels": [{"id": "p", "name": name, "sections": [{"id": self.one("s", "section-cbc43218-6ad6-4ff3-8538-bc84f90c796c-1"), "title": self.one("GFN Thursday", "More"), "seeMoreInfo": {"filterIds": ["f"]},
                                       "items": [{"__typename": "GameItem", "app": game()} for _ in range(self.random.randint(0, 3))]}]}]}} if self.chance(0.7) else self.payload("GameItem", "MarketingItem")
        routes = []
        for _ in range(self.random.randint(1, 3)):
            routes += [route("GET /vpc", lambda: {"requestStatus": {"serverId": self.one("NP-AMS-06", "fixture-vpc") if self.chance(0.95) else ""}}), route("OpenNowGame", exact), route("GetLibraryApps", page), route("sortString", page),
                       route("GetStorePanels", lambda: panels("MAIN")), route("GetGameSection", lambda: panels(self.one("FAVORITES", "FAVORITES", "MAIN"))), stored("panels%2FMarquee", lambda: self.payload("MarketingItem", "GameItem", "FilterItem")),
                       stored("requestType=filterGroup", lambda: definitions), route("appStoreDefinitions", stores), route("genreDefinitions", lambda: {"data": {"genreDefinitions": [{"genre": "RPG", "label": "RPG"}]}}),
                       route("subscriptionDefinitions", lambda: {"data": {"subscriptionDefinitions": [{"subscription": "GAMEPASS", "label": "Game Pass", "primaryStore": "XBOX"}]}}), route("userAccount", user),
                       route("GET /subscription", membership), route("OpenNowStoreClientApps", lambda: apps(self.one([], [client], [game(), client]), {})),
                       route("overallGfnSupportedLanguages", lambda: {"data": {"overallGfnSupportedLanguages": [{"language": self.one("en_US", "nl_NL", "auto")}, {"language": "de_DE"}]}})]
        routes += [["grant_type=", 200, {"access_token": "renewed-access", "expires_in": 7200}] if self.chance(0.7) else ["grant_type=", 400, {"error": "other"}], ["Bearer ", 200, {"sub": "fixture-account", "email": "fixture@example.invalid"}]]
        for root in ("addFavoriteApp", "removeFavoriteApp", "addOwnedVariant", "removeOwnedVariant", "selectOwnedVariant"):
            routes += [route(root, lambda: {"data": {root: {"app": {"id": id()}}}, **self.one({}, {}, {"errors": [{"message": "m", "extensions": {"code": self.one("DENIED", "no spaces")}, "path": [root, 3]}]})})]
        flag = lambda: self.one({}, {}, {"refresh": True})
        browse = lambda: {**flag(), **self.pick(limit=lambda: self.one(1, 24, 100), cursor=lambda: self.one("", "", "next-1"), searchQuery=lambda: self.one("", "", " doom "))}
        def call():
            name, params = self.one(
                ("game", self.one({"appId": id()}, {"variantId": self.one("123", "0", "x")}, {})), ("library", {**browse(), **self.pick(catalogRevision=lambda: self.one(0, 0, 2), traversalId=lambda: self.one("t", 5))}),
                ("store", {**browse(), **self.one({}, {}, {"filterId": self.one("steam", "steam", "bad", "gone")}, {"sortId": self.one("last_added", "odd", "gone")}), **self.one({}, {}, {"revalidate": True})}),
                ("local", {**browse(), **self.pick(searchQuery=lambda: self.one("", "fixture", "zz"))}), ("presentation", {"section": self.one("panels", "marquee", "filters", "newlyAdded", "other"), "metadataOnly": self.one(True, False)}),
                ("favorites", {}), ("definitions", flag()), ("languages", flag()), ("inspect", {"appId": id(), "variantId": "123", **self.one({}, {}, {"storeLaunch": self.one(True, "x")})}), ("store_launch", {}),
                *[(f"catalog.{name}", {"appId": id(), "variantId": self.one("123", "123", "9"), "confirmedExistingLicense": self.one(True, True, True, False)})
                  for name in ("favorites.add", "favorites.remove", "ownership.add", "ownership.remove", "ownership.select", "gone")])
            return {"call": name, "params": params}
        calls = [call() for _ in range(self.random.randint(1, 4))]
        if self.chance(0.4):
            calls.append(json.loads(json.dumps(calls[0])))
        return {"routes": routes, "calls": calls}

    def cases(self, count):
        for _ in range(min(count, 400)):
            yield "request", self.request()
        for _ in range(count):
            yield "game", self.app()
            yield "games", {"items": self.odd() if self.chance(0.03) else [self.app() for _ in range(self.random.randint(0, 2 if self.chance(0.7) else 8))]}
            yield "public", self.pick(status=lambda: "AVAILABLE", title=self.text, id=lambda: self.one("a", 5, -5, 2**64 - 1), store=lambda: self.one(" ", "Steam", ""), publisher=self.text,
                                      steamUrl=lambda: self.one("https://s.invalid/app/620/P", "/app/", "/app/62x", "/app/1/app/2", "/app/7", "/app//app/8", "none", "/app/a/app/9/"))
            yield "feature", {"features": self.one(self.many(self.feature), self.feature(), self.odd()), "key": "RTX_ENABLED"}
            yield "images", self.pick(value=lambda: self.one(self.image(), self.odd(), [self.odd(), self.odd()]), images=self.images, uuid=lambda: self.one("", "u"), id=lambda: self.one("", "i"),
                                      launchAppId=lambda: "l", errors=lambda: self.many(lambda: self.pick(message=self.text)))
            yield "url", self.url()
            browse = {id: {"uuid": self.one(id, "same"), "title": self.one("Browsed", "", 3), "publisherName": "B"} for id in IDS[:4] if self.chance(0.1)}
            yield "marquee", {"payload": self.payload("MarketingItem", "GameItem", "FilterItem"), "browse": browse}
            yield "panels", {"payload": self.payload("GameItem", "GameItem", "GameItem", "MarketingItem"), "browse": browse}
            yield "projection", {"payload": self.payload("GameItem"), "section": self.one("newlyAdded", "panels")}
            yield "definitions", self.filters()
            yield "id", self.pick(id=lambda: self.random.choice(IDS), mode=lambda: self.one("required", "optional"))
            yield "launch", {"game": self.game(), "appId": "app", "variantId": self.one("123", "123", "456", "+5", "0", "x"), "access": self.access(), "membership": self.one(self.membership(), "unavailable")}
            yield "store", {**self.pick(storeLaunch=lambda: self.one(True, False), store=lambda: self.one("STEAM", "EPIC")), "games": self.many(self.game), "game": self.game(), "appId": "app",
                            "variantId": self.one("123", "456"), "exact": self.one(True, False), "access": self.access(), "membership": self.membership()}
            yield "title", self.text()
            yield "dlss", self.dlss()
            yield "payload", self.answer()
            yield "panels_url", {"sha": self.text(), "id": self.text(), "variables": {"vpcId": self.text(), "panelNames": [self.text()]}, "type": self.one("panels/MainV2", self.text()), "query": self.text()}


def rust(work, cases, output):
    source = WORKSPACE.parent / "opennow-core"
    crate = work / "native/opennow-core"
    if not (work / "opennow-qt").exists():
        (work / "opennow-qt").symlink_to(WORKSPACE.parents[1] / "opennow-qt")
    shutil.copytree(source, crate, ignore=shutil.ignore_patterns("target"), dirs_exist_ok=True)
    shutil.copy(HERE / "parity.rs", crate / "src/gfn/blood_parity.rs")
    service = (crate / "src/gfn.rs").read_text()
    live = "url::Url::parse(GRAPHQL_URL).expect"
    assert service.count(live) == 1
    # The storefront documents have no endpoint setting; without this they would go to NVIDIA.
    service = service.replace(live, "url::Url::parse(&blood_parity::storefront()).expect")
    (crate / "src/gfn.rs").write_text(service + "\n#[cfg(test)]\nmod blood_parity;\n")
    for name, functions in PRIVATE.items():
        path = crate / "src/gfn" / name
        text = path.read_text()
        for function in functions:
            text, found = re.subn(rf"(?m)^fn {function}\b", f"pub(super) fn {function}", text)
            assert found == 1, function
        path.write_text(text)
    manifest = (crate / "Cargo.toml").read_text()
    if not re.search(r"(?m)^http = ", manifest):
        (crate / "Cargo.toml").write_text(manifest.replace("[dependencies]\n", '[dependencies]\nhttp = "1"\n', 1))
    subprocess.run(["cargo", "test", "--quiet", "--bin", "opennow-core", "blood_parity"], cwd=crate, check=True,
                   env={**os.environ, "PARITY_IN": str(cases), "PARITY_OUT": str(output)})


def blood(work, cases, output):
    program = work / "catalog-parity"
    subprocess.run(["blood", "build", "core_gfn.gfn.parity.main", "-o", str(program)], cwd=WORKSPACE, check=True)
    with open(cases, "rb") as source, open(output, "wb") as target:
        subprocess.run([str(program)], stdin=source, stdout=target, check=True)


def record(options):
    """Writes service calls, with what Rust sent and returned, for service_parity_tests.blood."""
    generator = Generator(options.seed)
    cases = [generator.scenario() for _ in range(options.cases)]
    source, output = options.work / "scenarios.txt", options.work / "scenarios-rust.txt"
    source.write_text("".join(f"service\t{json.dumps(case, ensure_ascii=False)}\n" for case in cases), encoding="utf-8", newline="")
    rust(options.work, source, output)
    answers = output.read_text(encoding="utf-8").split("\n")[:len(cases)]
    for case, answer in zip(cases, answers):
        sent = ["\r\n".join([line, *headers, body]) for line, headers, body in json.loads(answer)["sent"]]
        case["routes"] = [route for route in case["routes"] if any(route[0].lower() in request.lower() for request in sent)]
    lines = [f'{{"case":{json.dumps(case, ensure_ascii=False)},"rust":{answer}}}\n' for case, answer in zip(cases, answers)]
    options.record.write_text("".join(line for line in lines if len(line) <= options.longest), encoding="utf-8", newline="")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--record", type=pathlib.Path, help="only record --cases service scenarios to this file")
    parser.add_argument("--longest", type=int, default=1 << 30, help="leave longer scenarios out of the recording")
    parser.add_argument("--cases", type=int, default=3000)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--work", type=pathlib.Path, default=pathlib.Path("/tmp/catalog-parity"))
    options = parser.parse_args()
    options.work.mkdir(parents=True, exist_ok=True)
    if options.record:
        return record(options)
    cases = list(Generator(options.seed).cases(options.cases))
    source = options.work / "cases.txt"
    source.write_text("".join(f"{name}\t{json.dumps(document, ensure_ascii=False)}\n" for name, document in cases), encoding="utf-8", newline="")
    answers = []
    for name, half in (("rust", rust), ("blood", blood)):
        output = options.work / f"{name}.txt"
        half(options.work, source, output)
        answers.append(output.read_bytes().split(b"\n")[:-1])
    names = [name for name, _ in cases] + ["character"] * (0x110000 - 0x800)
    if not len(names) == len(answers[0]) == len(answers[1]):
        sys.exit(f"{len(names)} cases, {len(answers[0])} Rust answers, {len(answers[1])} Blood answers")
    totals, failures, kinds = {}, {}, {}
    for at, (name, expected, actual) in enumerate(zip(names, *answers)):
        totals[name] = totals.get(name, 0) + 1
        kinds.setdefault(name, set()).add(expected)
        if expected != actual:
            failures.setdefault(name, []).append(at)
    for name, total in totals.items():
        print(f"{name}: {total - len(failures.get(name, []))}/{total} equal, {len(kinds[name])} different answers")
    for name, found in failures.items():
        for at in sorted(found, key=lambda at: len(answers[0][at]))[:3]:
            document = json.dumps(cases[at][1], ensure_ascii=False)[:3000] if at < len(cases) else ""
            print(f"\n{name} {document}\n  rust  {answers[0][at].decode()[:3000]}\n  blood {answers[1][at].decode()[:3000]}")
    sys.exit(1 if failures else 0)


main()
