use serenity::all::{
    CommandInteraction, CreateEmbed, CreateInteractionResponseFollowup, Route, Timestamp, UserId,
};
use serenity::http::LightMethod;
use serenity::http::Request;
use serenity::json::Value;
use serenity::prelude::Context;

use super::respond_ephemeral_embed;
use crate::utils::image::update_avatar_size;
use crate::utils::{tr, Lang};

async fn fetch_discord_json(
    ctx: &Context,
    route: Route<'_>,
    lng: Lang,
    not_found_key: &str,
    length_key: &str,
) -> String {
    let request = Request::new(route, LightMethod::Get);

    match ctx.http.request(request).await {
        Ok(response) => match response.bytes().await {
            Ok(body_bytes) => match serde_json::from_slice::<Value>(&body_bytes) {
                Ok(json_value) => {
                    let response_json =
                        serde_json::to_string_pretty(&json_value).unwrap_or_default();
                    let mut txt = format!(
                        "```json\n{}```",
                        response_json.replace('`', "\\`").replace('@', "＠")
                    );

                    if txt.len() > 4096 {
                        txt = format!("{}: ({})", tr(lng, length_key), txt.len());
                    }

                    txt
                }
                Err(_) => tr(lng, "SPY_JSON_PARSE_FAILED").to_string(),
            },
            Err(_) => tr(lng, "SPY_BODY_READ_FAILED").to_string(),
        },
        Err(_) => tr(lng, not_found_key).to_string(),
    }
}

pub async fn handle_spy_data(ctx: &Context, command: &CommandInteraction, lng: Lang) {
    let respstr = if let Some(message_id) = command.data.target_id {
        let route = Route::ChannelMessage {
            channel_id: command.channel_id.get().into(),
            message_id: message_id.get().into(),
        };
        fetch_discord_json(
            ctx,
            route,
            lng,
            "SPY_MESSAGE_NOT_FOUND",
            "SPY_MESSAGE_TOO_LONG",
        )
        .await
    } else {
        tr(lng, "COMMON_MESSAGE_ID_FAILED").to_string()
    };

    respond_ephemeral_embed(ctx, command, &respstr).await;
}

pub async fn handle_spy_channel(ctx: &Context, command: &CommandInteraction, lng: Lang) {
    let route = Route::Channel {
        channel_id: command.channel_id.get().into(),
    };
    let respstr = fetch_discord_json(
        ctx,
        route,
        lng,
        "SPY_CHANNEL_NOT_FOUND",
        "SPY_DATA_TOO_LONG",
    )
    .await;

    respond_ephemeral_embed(ctx, command, &respstr).await;
}

pub async fn handle_spy_profile(ctx: &Context, command: &CommandInteraction, lng: Lang) {
    if let Err(e) = command.defer(&ctx.http).await {
        eprintln!("[ERROR] Command defer(): {:?}", e);
        return;
    }

    if let Some(opt) = command.data.options.first() {
        if let Some(userid) = opt.value.as_user_id() {
            let user_id = UserId::new(userid.into());

            if let Ok(user) = user_id.to_user(&ctx.http).await {
                let username = user.name.clone();
                let mut embed = CreateEmbed::new()
                    .title(userid.get().to_string())
                    .color(0xFFAAAA)
                    .timestamp(Timestamp::now());
                let global_display_name =
                    user.global_name.clone().unwrap_or_else(|| username.clone());

                if let Some(guild_id) = command.guild_id {
                    if let Ok(member) = guild_id.member(&ctx.http, user_id).await {
                        if let Some(ref servername) = member.nick {
                            embed = embed.description(format!(
                                "**{}:** `{}`\n**{}:** `{}`\n**{}:** `{}`",
                                tr(lng, "SPY_NAME"),
                                username,
                                tr(lng, "SPY_GLOBAL_NAME"),
                                global_display_name,
                                tr(lng, "SPY_SERVER_NAME"),
                                servername
                            ));
                        } else {
                            embed = embed.description(format!(
                                "**{}:** `{}`\n**{}:** `{}`",
                                tr(lng, "SPY_NAME"),
                                username,
                                tr(lng, "SPY_GLOBAL_NAME"),
                                global_display_name
                            ));
                        }
                        let userfaceup = update_avatar_size(&user.face());
                        let thumbnail_url = if let Some(guild_avatar) = member.avatar_url() {
                            if let Some(option) = command.data.options.get(1) {
                                if let Some(isserver) = option.value.as_bool() {
                                    if isserver {
                                        update_avatar_size(&guild_avatar)
                                    } else {
                                        userfaceup
                                    }
                                } else {
                                    userfaceup
                                }
                            } else {
                                userfaceup
                            }
                        } else {
                            userfaceup
                        };
                        embed = embed.thumbnail(thumbnail_url);
                    } else {
                        match ctx.http.get_user(user_id).await {
                            Ok(user) => {
                                embed = embed
                                    .thumbnail(update_avatar_size(&user.face()))
                                    .description(format!(
                                        "**{}:** `{}`",
                                        tr(lng, "SPY_NAME"),
                                        user.name
                                    ));
                            }
                            Err(e) => {
                                eprintln!("[ERROR] get_user_info: {:?}", e);
                                embed = embed.description(tr(lng, "SPY_USER_NOT_FOUND"));
                            }
                        }
                    }
                }
                if let Err(e) = command
                    .create_followup(
                        &ctx.http,
                        CreateInteractionResponseFollowup::new().add_embed(embed),
                    )
                    .await
                {
                    eprintln!("[ERROR] spy_profile response: {:?}", e);
                }
            } else if let Err(e) = command
                .create_followup(
                    &ctx.http,
                    CreateInteractionResponseFollowup::new().content(tr(lng, "SPY_USER_NOT_FOUND")),
                )
                .await
            {
                eprintln!("[ERROR] spy_profile response: {:?}", e);
            }
        } else if let Err(e) = command
            .create_followup(
                &ctx.http,
                CreateInteractionResponseFollowup::new()
                    .content(tr(lng, "SPY_USER_ID_EMPTY"))
                    .ephemeral(true),
            )
            .await
        {
            eprintln!("[ERROR] Command create_response(): {:?}", e);
        }
    }
}
