//! What avatars wear: Roblox's own free items, and the requests an account makes
//! to get and to wear them.
//!
//! Nothing here can cost anything. Only items that Roblox itself gives away get
//! into the list, that is looked up again right before an account asks for one, and
//! the price in that request is always 0.

use serde_json::{Value, json};
use windows::Win32::System::Com::CoCreateGuid;

use super::*;
use crate::avatars::{Asset, Avatar, Body, Group, Item, Piece, Step, kind};
use crate::model::preset::ItemId;

/// The account that Roblox's own items are from.
const ROBLOX: u64 = 1;
/// So many pages of 120 there are at most. Today there are two.
const MOST_PAGES: usize = 20;

/// Some free items can only be had inside a game, others also from the shop.
fn is_in_shop(place: Option<&str>) -> bool {
    place.is_some_and(|place| place.starts_with("Shop"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Offer {
    id: u64,
    item_type: String,
    asset_type: Option<u16>,
    bundle_type: Option<u16>,
    name: String,
    price: Option<u64>,
    creator_target_id: Option<u64>,
    creator_type: Option<String>,
    collectible_item_id: Option<String>,
    sale_location_type: Option<String>,
    #[serde(default)]
    bundled_items: Vec<Part>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Part {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(rename = "type")]
    what: String,
    asset_type: Option<u16>,
}

/// An asset as Roblox has it on an avatar.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Worn {
    id: u64,
    asset_type: Kind,
    meta: Option<Value>,
}

#[derive(Deserialize)]
struct Kind {
    id: u16,
}

impl Offer {
    /// None if it isn't free, not from Roblox, not in the shop or nothing to wear.
    fn item(self) -> Option<Item> {
        let is_free = self.price == Some(0)
            && self.creator_target_id == Some(ROBLOX)
            && self.creator_type.as_deref() == Some("User")
            && is_in_shop(self.sale_location_type.as_deref());
        let collectible = self.collectible_item_id.filter(|_| is_free)?;
        let (id, assets) = match self.item_type.as_str() {
            "Asset" => (
                ItemId::Asset(self.id),
                vec![Asset::new(self.id, self.asset_type?)],
            ),
            "Bundle" => {
                let assets = self.bundled_items.iter();
                let assets = assets.filter_map(|part| Some(Asset::new(part.id, part.asset_type?)));
                (ItemId::Bundle(self.id), assets.collect())
            }
            _ => return None,
        };
        if assets.is_empty() || !assets.iter().all(|asset| kind::is_worn(asset.kind)) {
            return None;
        }
        let is_character = matches!(id, ItemId::Bundle(_)) && self.bundle_type == Some(1);
        // There can be one more with only the head.
        let mut figures = self.bundled_items.iter();
        let figures = figures.by_ref().filter(|part| part.what == "UserOutfit");
        let figures: Vec<&Part> = figures.collect();
        let named = figures.iter().find(|part| part.name == self.name);
        let figure = named.or(figures.first());
        Some(Item {
            id,
            name: self.name,
            picture: None,
            group: match is_character {
                true => Group::Characters,
                false => Group::of(assets[0].kind),
            },
            assets,
            figure: figure.filter(|_| is_character).map(|part| part.id),
            collectible,
        })
    }
}

impl From<Worn> for Asset {
    fn from(worn: Worn) -> Asset {
        let usual = Asset::new(worn.id, worn.asset_type.id);
        Asset {
            meta: worn.meta.or(usual.meta),
            ..usual
        }
    }
}

impl Web {
    /// All that Roblox itself gives away for avatars, with pictures.
    pub async fn free_items(&self) -> Result<Vec<Item>, WebError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Page {
            // One that can't be read is no reason to go without the others.
            data: Vec<Value>,
            next_page_cursor: Option<String>,
        }

        let mut items: Vec<Item> = Vec::new();
        let mut cursor = String::new();
        for _ in 0..MOST_PAGES {
            let path = "/v2/search/items/details?CreatorTargetId=1&CreatorType=User\
                        &MaxPrice=0&Limit=120";
            let mut url = Url::parse(&self.url("catalog", path)).expect("it is an address");
            if !cursor.is_empty() {
                url.query_pairs_mut().append_pair("Cursor", &cursor);
            }
            let request = self.client.get(url);
            let page: Page = read(self.send(request, None, &mut 0).await?).await?;
            let offers = page.data.into_iter().map(serde_json::from_value::<Offer>);
            for item in offers.filter_map(|offer| offer.ok()?.item()) {
                if !items.iter().any(|other| other.id == item.id) {
                    items.push(item);
                }
            }
            match page.next_page_cursor.filter(|next| !next.is_empty()) {
                Some(next) => cursor = next,
                None => break,
            }
        }
        self.add_pictures(&mut items).await;
        Ok(items)
    }

    /// The items can be used without theirs.
    async fn add_pictures(&self, items: &mut [Item]) {
        for (kind, path) in [
            ("Asset", "/v1/assets?assetIds="),
            ("Bundle", "/v1/bundles/thumbnails?bundleIds="),
        ] {
            let ids: Vec<String> = items
                .iter()
                .filter(|item| item.id.kind() == kind)
                .map(|item| item.id.number().to_string())
                .collect();
            for group in ids.chunks(100) {
                let path = format!("{path}{}&size=150x150&format=Png", group.join(","));
                let mut pictures = self.pictures(&path).await.unwrap_or_default();
                for item in items.iter_mut().filter(|item| item.id.kind() == kind) {
                    item.picture = pictures.remove(&item.id.number()).or(item.picture.take());
                }
            }
        }
    }

    /// What it takes to get and to wear the items. Leaves out those that aren't
    /// free or not in the shop any more.
    pub async fn pieces(&self, items: &[Item]) -> Result<Vec<Piece>, WebError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Sale {
            collectible_item_id: String,
            collectible_product_id: Option<String>,
            price: Option<u64>,
            creator_id: Option<u64>,
            creator_type: Option<String>,
            item_target_id: Option<u64>,
            sale_location_type: Option<String>,
        }

        if items.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<&str> = items.iter().map(|item| &*item.collectible).collect();
        let request = self
            .client
            .post(self.url("apis", "/marketplace-items/v1/items/details"))
            .header(CONTENT_TYPE, "application/json")
            .body(json!({"itemIds": ids}).to_string());
        let sales: Vec<Value> = read(self.send(request, None, &mut 0).await?).await?;
        let sales: Vec<Sale> = sales
            .into_iter()
            .filter_map(|sale| serde_json::from_value(sale).ok())
            .collect();

        let mut pieces = Vec::new();
        for item in items {
            let mut offers = sales.iter();
            let sale = offers.find(|sale| {
                sale.collectible_item_id == item.collectible
                    && sale.item_target_id == Some(item.id.number())
                    && sale.price == Some(0)
                    && sale.creator_id == Some(ROBLOX)
                    && sale.creator_type.as_deref() == Some("User")
                    && is_in_shop(sale.sale_location_type.as_deref())
            });
            let Some(product) = sale.and_then(|sale| sale.collectible_product_id.clone()) else {
                continue;
            };
            let (assets, body) = match item.figure {
                Some(figure) => {
                    let (assets, body) = self.figure(figure).await?;
                    (assets, Some(body))
                }
                None => (item.assets.clone(), None),
            };
            pieces.push(Piece {
                id: item.id,
                collectible: item.collectible.clone(),
                product,
                assets,
                body,
            });
        }
        Ok(pieces)
    }

    /// The whole character as Roblox made it.
    async fn figure(&self, id: u64) -> Result<(Vec<Asset>, Body), WebError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Answer {
            outfit_model: Model,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Model {
            assets: Vec<Worn>,
            body_colors: Colors,
            scale: Value,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Colors {
            head_color: String,
            torso_color: String,
            right_arm_color: String,
            left_arm_color: String,
            right_leg_color: String,
            left_leg_color: String,
        }

        let url = self.url("avatar", &format!("/v4/outfits/{id}/details"));
        let answer = self.send(self.client.get(url), None, &mut 0).await?;
        let Answer { outfit_model } = read(answer).await?;
        let colors = outfit_model.body_colors;
        let body = Body {
            scales: outfit_model.scale,
            colors: Some(json!({
                "headColor3": colors.head_color,
                "torsoColor3": colors.torso_color,
                "rightArmColor3": colors.right_arm_color,
                "leftArmColor3": colors.left_arm_color,
                "rightLegColor3": colors.right_leg_color,
                "leftLegColor3": colors.left_leg_color,
            })),
        };
        let assets = outfit_model.assets.into_iter().map(Asset::from);
        Ok((assets.collect(), body))
    }

    /// What the account wears.
    pub async fn avatar(&self, s: &Secret) -> Reply<Avatar, AccountError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Answer {
            /// 1 and 3, or R6 and R15.
            player_avatar_type: Value,
            assets: Vec<Worn>,
        }

        let mut session = Session::new(s);
        let request = self.client.get(self.url("avatar", "/v2/avatar/avatar"));
        let answer = self.account_answer(request, &mut session).await;
        session.reply(answer.and_then(|body| {
            let avatar: Answer =
                serde_json::from_slice(&body).map_err(|_| AccountError::Refused)?;
            let what = avatar.player_avatar_type;
            Ok(Avatar {
                is_r6: what == json!(1) || what == json!("R6"),
                assets: avatar.assets.into_iter().map(Asset::from).collect(),
            })
        }))
    }

    pub async fn owns(&self, s: &Secret, user_id: u64, item: ItemId) -> Reply<bool, AccountError> {
        let (kind, id) = (item.kind(), item.number());
        let path = format!("/v1/users/{user_id}/items/{kind}/{id}/is-owned");
        let mut session = Session::new(s);
        let request = self.client.get(self.url("inventory", &path));
        let answer = self.account_answer(request, &mut session).await;
        session.reply(
            answer.and_then(|body| serde_json::from_slice(&body).or(Err(AccountError::Refused))),
        )
    }

    /// Gets the item for the account. Roblox does it only for the price in the
    /// request, and that is 0.
    pub async fn take(&self, s: &Secret, user_id: u64, piece: &Piece) -> Reply<(), AccountError> {
        #[derive(Default, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        struct Done {
            purchased: bool,
            error_message: Option<String>,
        }

        let mut session = Session::new(s);
        // One of its own for every request, so that Roblox knows them apart.
        // SAFETY: It only makes a number.
        let Ok(key) = (unsafe { CoCreateGuid() }) else {
            return session.reply(Err(AccountError::Refused));
        };
        let path = format!(
            "/marketplace-sales/v1/item/{}/purchase-item",
            piece.collectible
        );
        let body = json!({
            "collectibleItemId": piece.collectible,
            "collectibleProductId": piece.product,
            "expectedCurrency": 1,
            "expectedPrice": 0,
            "expectedPurchaserId": user_id.to_string(),
            "expectedPurchaserType": "User",
            "expectedSellerId": ROBLOX,
            "expectedSellerType": "User",
            "idempotencyKey": format!("{key:?}").to_lowercase(),
        });
        let answer = self.post("apis", &path, &body, &mut session).await;
        session.reply(answer.and_then(|body| {
            let done: Done = serde_json::from_slice(&body).unwrap_or_default();
            let has_it = done.error_message.is_some_and(|message| {
                let message = message.to_lowercase().replace(' ', "");
                message.contains("alreadyown")
            });
            match done.purchased || has_it {
                true => Ok(()),
                false => Err(AccountError::Refused),
            }
        }))
    }

    /// One of the steps to a new look. Answers with the assets that the account
    /// can't wear.
    pub async fn wear(&self, s: &Secret, step: Step<'_>) -> Reply<Vec<u64>, AccountError> {
        #[derive(Default, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        struct Done {
            success: Option<bool>,
            invalid_asset_ids: Option<Vec<u64>>,
        }

        let (path, body) = match step {
            Step::NewBody => (
                "/v1/avatar/set-player-avatar-type",
                json!({"playerAvatarType": 3}),
            ),
            Step::Assets(assets) => {
                let assets = assets.iter().map(|asset| match &asset.meta {
                    Some(meta) => json!({"id": asset.id, "meta": meta}),
                    None => json!({"id": asset.id}),
                });
                let assets = json!({"assets": assets.collect::<Vec<_>>()});
                ("/v2/avatar/set-wearing-assets", assets)
            }
            Step::Scales(scales) => ("/v1/avatar/set-scales", scales.clone()),
            Step::Colors(colors) => ("/v2/avatar/set-body-colors", colors.clone()),
            Step::Picture => ("/v1/avatar/redraw-thumbnail", json!({})),
        };
        let mut session = Session::new(s);
        let answer = self.post("avatar", path, &body, &mut session).await;
        session.reply(answer.and_then(|body| {
            let done: Done = serde_json::from_slice(&body).unwrap_or_default();
            let missing = done.invalid_asset_ids.unwrap_or_default();
            match done.success == Some(false) && missing.is_empty() {
                true => Err(AccountError::Refused),
                false => Ok(missing),
            }
        }))
    }

    async fn post(
        &self,
        host: &str,
        path: &str,
        body: &Value,
        session: &mut Session,
    ) -> Result<Vec<u8>, AccountError> {
        let request = self
            .client
            .post(self.url(host, path))
            .header(REFERER, "https://www.roblox.com/")
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_string());
        self.account_answer(request, session).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_json, header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const SHIRT: &str = "shirt-item";
    const KNIGHT: &str = "knight-item";

    fn ok(body: Value) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(body)
    }

    fn secret() -> Secret {
        Secret::new("fake-test-cookie")
    }

    async fn mount(server: &MockServer, verb: &str, at: &str, answer: ResponseTemplate) {
        Mock::given(method(verb))
            .and(path(at))
            .respond_with(answer)
            .mount(server)
            .await;
    }

    fn shirt() -> Value {
        json!({
            "id": 5, "itemType": "Asset", "assetType": 11, "name": "Shirt", "price": 0,
            "creatorTargetId": 1, "creatorType": "User", "collectibleItemId": SHIRT,
            "saleLocationType": "ShopAndAllExperiences",
        })
    }

    fn knight() -> Value {
        json!({
            "id": 6, "itemType": "Bundle", "bundleType": 1, "name": "Knight", "price": 0,
            "creatorTargetId": 1, "creatorType": "User", "collectibleItemId": KNIGHT,
            "saleLocationType": "ShopOnly",
            "bundledItems": [
                {"id": 60, "name": "Arm", "type": "Asset", "assetType": 28},
                {"id": 62, "name": "Knight Head", "type": "UserOutfit"},
                {"id": 61, "name": "Knight", "type": "UserOutfit"},
            ],
        })
    }

    fn with(mut offer: Value, name: &str, value: Value) -> Value {
        offer[name] = value;
        offer
    }

    fn sale(collectible: &str, id: u64) -> Value {
        json!({
            "collectibleItemId": collectible, "collectibleProductId": "product",
            "price": 0, "creatorId": 1, "creatorType": "User", "itemTargetId": id,
            "saleLocationType": "ShopAndAllExperiences",
        })
    }

    fn items() -> Vec<Item> {
        let offers = [shirt(), knight()].map(serde_json::from_value::<Offer>);
        let items = offers.map(|offer| offer.unwrap().item().unwrap());
        items.into()
    }

    #[test]
    fn only_free_items_of_roblox_are_listed() {
        let item = |offer: Value| serde_json::from_value::<Offer>(offer).unwrap().item();
        assert_eq!(item(shirt()).unwrap().group, Group::Clothes);
        let found = item(knight()).unwrap();
        assert_eq!((found.group, found.figure), (Group::Characters, Some(61)));
        assert_eq!(found.assets.len(), 1);
        for (name, value) in [
            ("price", json!(5)),
            ("price", Value::Null),
            ("creatorTargetId", json!(7)),
            ("creatorType", json!("Group")),
            ("collectibleItemId", Value::Null),
            ("saleLocationType", json!("ExperiencesDevApiOnly")),
            ("saleLocationType", Value::Null),
            // An emote and a background.
            ("assetType", json!(61)),
            ("assetType", json!(92)),
        ] {
            assert_eq!(item(with(shirt(), name, value)), None, "{name}");
        }
    }

    #[tokio::test]
    async fn all_pages_are_read_and_the_pictures_belong_to_the_items() {
        let server = MockServer::start().await;
        let at = "/v2/search/items/details";
        let second = json!({"data": [knight(), shirt()], "nextPageCursor": null});
        Mock::given(path(at))
            .and(query_param("Cursor", "a+b/c="))
            .respond_with(ok(second))
            .with_priority(1)
            .mount(&server)
            .await;
        let first = json!({"data": [shirt(), {"id": "?"}], "nextPageCursor": "a+b/c="});
        mount(&server, "GET", at, ok(first)).await;
        let picture = |id, name| {
            let url = format!("https://tr.rbxcdn.com/{name}");
            ok(json!({"data": [{"targetId": id, "state": "Completed", "imageUrl": url}]}))
        };
        mount(&server, "GET", "/v1/assets", picture(5, "shirt")).await;
        mount(
            &server,
            "GET",
            "/v1/bundles/thumbnails",
            picture(6, "knight"),
        )
        .await;

        let items = Web::with_base(&server.uri()).free_items().await.unwrap();
        let ids: Vec<ItemId> = items.iter().map(|item| item.id).collect();
        assert_eq!(ids, [ItemId::Asset(5), ItemId::Bundle(6)]);
        let pictures = items.iter().map(|item| item.picture.as_deref().unwrap());
        let expected = [
            "https://tr.rbxcdn.com/shirt",
            "https://tr.rbxcdn.com/knight",
        ];
        assert!(pictures.eq(expected));
    }

    #[tokio::test]
    async fn a_character_comes_with_its_body() {
        let server = MockServer::start().await;
        let sales = json!([sale(KNIGHT, 6), sale(SHIRT, 5)]);
        mount(
            &server,
            "POST",
            "/marketplace-items/v1/items/details",
            ok(sales),
        )
        .await;
        let colors = json!({
            "headColor": "000001", "torsoColor": "000002", "rightArmColor": "000003",
            "leftArmColor": "000004", "rightLegColor": "000005", "leftLegColor": "000006",
        });
        let meta = json!({"order": 8, "puffiness": 1.0, "version": 1});
        let outfit = json!({"outfitModel": {
            "assets": [
                {"id": 60, "assetType": {"id": 28}},
                {"id": 63, "assetType": {"id": 41}, "meta": meta},
            ],
            "bodyColors": colors,
            "scale": {"height": 1.0, "bodyType": 0.3},
        }});
        mount(&server, "GET", "/v4/outfits/61/details", ok(outfit)).await;

        let web = Web::with_base(&server.uri());
        let pieces = web.pieces(&items()).await.unwrap();
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].body, None);
        assert_eq!(pieces[0].product, "product");
        let body = pieces[1].body.as_ref().unwrap();
        assert_eq!(body.scales["bodyType"], 0.3);
        assert_eq!(body.colors.as_ref().unwrap()["leftLegColor3"], "000006");
        assert_eq!(pieces[1].assets[1].meta, Some(meta));
    }

    #[tokio::test]
    async fn what_isnt_free_any_more_is_never_asked_for() {
        for (name, value) in [
            ("price", json!(1)),
            ("price", Value::Null),
            ("creatorId", json!(2)),
            ("creatorType", json!("Group")),
            ("itemTargetId", json!(9)),
            ("collectibleProductId", Value::Null),
            ("saleLocationType", json!("ExperiencesDevApiOnly")),
            ("saleLocationType", Value::Null),
        ] {
            let server = MockServer::start().await;
            let sales = json!([with(sale(SHIRT, 5), name, value)]);
            mount(
                &server,
                "POST",
                "/marketplace-items/v1/items/details",
                ok(sales),
            )
            .await;
            let web = Web::with_base(&server.uri());
            assert_eq!(web.pieces(&items()[..1]).await, Ok(Vec::new()), "{name}");
        }
    }

    fn piece() -> Piece {
        Piece {
            id: ItemId::Asset(5),
            collectible: SHIRT.into(),
            product: "product".into(),
            assets: vec![Asset::new(5, 11)],
            body: None,
        }
    }

    #[tokio::test]
    async fn an_item_is_only_taken_for_nothing() {
        let at = format!("/marketplace-sales/v1/item/{SHIRT}/purchase-item");
        for (answer, expected) in [
            (json!({"purchased": true}), Ok(())),
            (json!({"purchased": false}), Err(AccountError::Refused)),
            (
                json!({"purchased": false, "errorMessage": "Already owned"}),
                Ok(()),
            ),
            (json!({}), Err(AccountError::Refused)),
        ] {
            let server = MockServer::start().await;
            mount(&server, "POST", &at, ok(answer)).await;
            let web = Web::with_base(&server.uri());
            assert_eq!(web.take(&secret(), 7, &piece()).await.value, expected);

            let sent = &server.received_requests().await.unwrap()[0];
            let body: Value = serde_json::from_slice(&sent.body).unwrap();
            assert_eq!(body["expectedPrice"], 0);
            assert_eq!(body["expectedSellerId"], 1);
            assert_eq!(body["expectedPurchaserId"], "7");
            assert_eq!(body["collectibleProductId"], "product");
            assert_eq!(body["idempotencyKey"].as_str().unwrap().len(), 36);
        }
    }

    #[tokio::test]
    async fn what_an_account_wears_and_has() {
        let server = MockServer::start().await;
        let avatar = json!({
            "playerAvatarType": "R6",
            "assets": [{"id": 5, "assetType": {"id": 11, "name": "Shirt"}}],
        });
        mount(&server, "GET", "/v2/avatar/avatar", ok(avatar)).await;
        let at = "/v1/users/7/items/Asset/5/is-owned";
        mount(&server, "GET", at, ok(json!(true))).await;
        let web = Web::with_base(&server.uri());

        let avatar = web.avatar(&secret()).await.value.unwrap();
        assert!(avatar.is_r6);
        assert_eq!(avatar.assets, [Asset::new(5, 11)]);
        let owns = web.owns(&secret(), 7, ItemId::Asset(5)).await;
        assert_eq!(owns.value, Ok(true));
    }

    #[tokio::test]
    async fn every_step_of_wearing_has_its_request() {
        let meta = json!({"order": 7, "puffiness": 0.0, "version": 1});
        let assets = [Asset::new(5, 11), Asset::new(8, 67)];
        let (scales, colors) = (json!({"height": 1.0}), json!({"headColor3": "000001"}));
        for (step, at, body) in [
            (
                Step::NewBody,
                "/v1/avatar/set-player-avatar-type",
                json!({"playerAvatarType": 3}),
            ),
            (
                Step::Assets(&assets),
                "/v2/avatar/set-wearing-assets",
                json!({"assets": [{"id": 5}, {"id": 8, "meta": meta}]}),
            ),
            (
                Step::Scales(&scales),
                "/v1/avatar/set-scales",
                scales.clone(),
            ),
            (
                Step::Colors(&colors),
                "/v2/avatar/set-body-colors",
                colors.clone(),
            ),
            (Step::Picture, "/v1/avatar/redraw-thumbnail", json!({})),
        ] {
            let server = MockServer::start().await;
            let token = ResponseTemplate::new(403).insert_header("x-csrf-token", "token");
            mount(&server, "POST", at, token).await;
            Mock::given(method("POST"))
                .and(path(at))
                .and(header("x-csrf-token", "token"))
                .and(body_json(body))
                .respond_with(ok(json!({"success": true})))
                .with_priority(1)
                .expect(1)
                .mount(&server)
                .await;
            let web = Web::with_base(&server.uri());
            assert_eq!(
                web.wear(&secret(), step).await.value,
                Ok(Vec::new()),
                "{at}"
            );
        }
    }

    #[tokio::test]
    async fn what_cant_be_worn_is_told() {
        for (answer, expected) in [
            (
                json!({"success": false, "invalidAssetIds": [5]}),
                Ok(vec![5]),
            ),
            (json!({"success": false}), Err(AccountError::Refused)),
        ] {
            let server = MockServer::start().await;
            mount(&server, "POST", "/v2/avatar/set-wearing-assets", ok(answer)).await;
            let web = Web::with_base(&server.uri());
            let assets = [Asset::new(5, 11)];
            let went = web.wear(&secret(), Step::Assets(&assets)).await;
            assert_eq!(went.value, expected);
        }
    }

    #[tokio::test]
    #[ignore = "asks the real Roblox, needs a network"]
    async fn real_free_items() {
        let web = Web::new(Requests::default());
        let items = web.free_items().await.unwrap();
        assert!(items.len() > 100, "{}", items.len());
        // The green block can only be had inside a game.
        let block = ItemId::Asset(117627132830661);
        assert!(items.iter().all(|item| item.id != block));
        assert!(items.iter().filter(|item| item.picture.is_some()).count() > 100);
        let characters = items.iter().filter(|item| item.figure.is_some());
        let some: Vec<Item> = characters.take(2).chain(&items[..3]).cloned().collect();
        let pieces = web.pieces(&some).await.unwrap();
        assert_eq!(pieces.len(), 5);
        assert!(pieces[0].body.is_some() && pieces[0].assets.len() > 5);
    }
}
