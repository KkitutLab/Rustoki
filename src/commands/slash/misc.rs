use chrono::Utc;
use serenity::all::{
    CommandInteraction, CreateAllowedMentions, CreateAttachment, CreateEmbed, CreateEmbedFooter,
    CreateInteractionResponse, CreateInteractionResponseMessage, Permissions,
};
use serenity::prelude::Context;
use sqlx::MySqlPool;
use std::sync::Arc;
use tokio::sync::Mutex;

use super::respond_ephemeral_embed;
use crate::response::{get_response, get_response_rich, get_special_response, Resp};
use crate::utils::{tr, Lang};

pub async fn handle_ping(ctx: &Context, command: &CommandInteraction) {
    let ts = command.id.created_at();
    let elapsed_ms = Utc::now().timestamp_millis() - ts.timestamp_millis();

    if let Err(e) = command
        .create_response(
            &ctx.http,
            CreateInteractionResponse::Message(
                CreateInteractionResponseMessage::new()
                    .embed(
                        CreateEmbed::new()
                            .title(format!("{}ms", elapsed_ms))
                            .footer(CreateEmbedFooter::new(format!(
                                "v{} ({})",
                                env!("CARGO_PKG_VERSION"),
                                env!("GIT_DESCRIBE")
                            )))
                            .color(0xFF8888),
                    )
                    .allowed_mentions(CreateAllowedMentions::new().empty_users()),
            ),
        )
        .await
    {
        eprintln!("[ERROR] Command create_response(): {:?}", e);
    }
}

pub async fn handle_dont_chat(
    ctx: &Context,
    command: &CommandInteraction,
    pool: &MySqlPool,
    blacklist_guilds: &Arc<Mutex<Vec<u64>>>,
    lng: Lang,
) {
    let respstr = if let Some(guild_id) = command.guild_id {
        if let Some(ref member) = command.member {
            if member
                .permissions
                .unwrap_or(Permissions::empty())
                .administrator()
            {
                if let Some(opt) = command.data.options.first() {
                    if let Some(set) = opt.value.as_bool() {
                        if set {
                            match sqlx::query("DELETE FROM message_blacklist_guild WHERE id = ?")
                                .bind(guild_id.get())
                                .execute(pool)
                                .await
                            {
                                Ok(_) => {
                                    {
                                        let mut guard = blacklist_guilds.lock().await;
                                        guard.retain(|&id| id != guild_id.get());
                                    }
                                    tr(lng, "DONT_CHAT_ALLOWED")
                                }
                                Err(_) => tr(lng, "DONT_CHAT_ALLOW_DB_ERROR"),
                            }
                        } else {
                            match sqlx::query(
                                "INSERT IGNORE INTO message_blacklist_guild (id) VALUES (?)",
                            )
                            .bind(guild_id.get())
                            .execute(pool)
                            .await
                            {
                                Ok(_) => {
                                    {
                                        let mut guard = blacklist_guilds.lock().await;
                                        guard.push(guild_id.get());
                                    }
                                    tr(lng, "DONT_CHAT_BLOCKED")
                                }
                                Err(_) => tr(lng, "DONT_CHAT_BLOCK_DB_ERROR"),
                            }
                        }
                    } else {
                        tr(lng, "COMMON_OPTION_INVALID")
                    }
                } else {
                    tr(lng, "COMMON_OPTION_MISSING")
                }
            } else {
                tr(lng, "COMMON_ADMIN_ONLY")
            }
        } else {
            tr(lng, "COMMON_MEMBER_INFO_FAILED")
        }
    } else {
        tr(lng, "COMMON_GUILD_ONLY")
    };

    respond_ephemeral_embed(ctx, command, respstr).await;
}

pub async fn handle_call(
    ctx: &Context,
    command: &CommandInteraction,
    resp: &Arc<Mutex<Vec<Resp>>>,
    lng: Lang,
) {
    let respstr;
    let mut attachment: Option<(Vec<u8>, &'static str)> = None;
    if let Some(opt) = command.data.options.first() {
        if let Some(message) = opt.value.as_str() {
            if message == "나" || message == "ME" {
                if let Some(rsp) =
                    get_response(resp, &format!("<@{}>", command.user.id.get())).await
                {
                    respstr = rsp;
                } else {
                    respstr = format!("{}{}", command.user.name, "은/는 DB에 없어");
                }
            } else if let Some(out) = get_response_rich(resp, message).await {
                respstr = out.text;
                attachment = out.image;
            } else if let Some(spmsg) = get_special_response(message, ctx).await {
                if spmsg.extra_note.starts_with("*sticker") {
                    respstr = "(여기선 스티커를 보낼 수가 없어)".to_string();
                } else {
                    if let Err(e) = command
                        .create_response(
                            &ctx.http,
                            CreateInteractionResponse::Message(spmsg.to_interaction_response()),
                        )
                        .await
                    {
                        eprintln!("[ERROR] Command create_response(): {:?}", e);
                    }
                    return;
                }
            } else {
                respstr = "?".to_string();
            }
        } else {
            respstr = tr(lng, "CALL_ANSWER_INVALID").to_string();
        }
    } else {
        respstr = tr(lng, "CALL_ANSWER_EMPTY").to_string();
    }

    let mut embed = CreateEmbed::new()
        .title(if respstr == "?" { "?" } else { "" })
        .description(if respstr == "?" { "" } else { &respstr })
        .color(0xFFAAAA);
    let mut msg_builder = CreateInteractionResponseMessage::new()
        .allowed_mentions(CreateAllowedMentions::new().empty_users());
    if let Some((png, filename)) = attachment {
        embed = embed.image(format!("attachment://{filename}"));
        msg_builder = msg_builder.add_file(CreateAttachment::bytes(png, filename));
    }
    msg_builder = msg_builder.embed(embed);

    if let Err(e) = command
        .create_response(
            &ctx.http,
            CreateInteractionResponse::Message(msg_builder),
        )
        .await
    {
        eprintln!("[ERROR] Command create_response(): {:?}", e);
    }
}
