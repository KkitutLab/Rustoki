use serenity::all::{
    Channel, ChannelType, CommandInteraction, CreateAllowedMentions, CreateEmbed,
    CreateInteractionResponse, CreateInteractionResponseMessage,
};
use serenity::prelude::Context;
use sqlx::MySqlPool;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

use super::respond_ephemeral_embed;
use crate::constants::BOT_USERID;
use crate::utils::{tr, Lang};

pub type TrapIdsStore = Arc<Mutex<HashMap<u64, (u64, Option<u64>)>>>;

pub async fn handle_trap_list(
    ctx: &Context,
    command: &CommandInteraction,
    trap_ids: &TrapIdsStore,
) {
    let trap_list = { trap_ids.lock().await.clone() };
    let mut list_string = String::new();
    list_string.push_str("```\n");
    list_string.push_str("+------------------+------------------+------------------+\n");
    list_string.push_str("| guild_id         | channel_id       | log_id           |\n");
    list_string.push_str("+------------------+------------------+------------------+\n");

    for (guild_id, (channel_id, log_id)) in trap_list {
        let log_str = match log_id {
            Some(v) => v.to_string(),
            None => "None".to_string(),
        };

        list_string.push_str(&format!(
            "| {:<16} | {:<16} | {:<16} |\n",
            guild_id, channel_id, log_str
        ));
    }

    list_string.push_str("+------------------+------------------+------------------+\n```");

    respond_ephemeral_embed(ctx, command, &list_string).await;
}

pub async fn handle_trap_set(
    ctx: &Context,
    command: &CommandInteraction,
    trap_ids: &TrapIdsStore,
    pool: &MySqlPool,
    lng: Lang,
) {
    let respstr;
    if let Some(guild_id) = command.guild_id {
        if let Some(opt0) = command.data.options.first() {
            if let Some(trigger_channel) = opt0.value.as_channel_id() {
                match ctx.http.get_channel(trigger_channel).await {
                    Ok(tri_ch) => match tri_ch {
                        Channel::Guild(ch) => {
                            if ch.guild_id == guild_id {
                                if ch.kind == ChannelType::Text {
                                    let log_channel =
                                        if let Some(opt1) = command.data.options.get(1) {
                                            if let Some(log_ch) = opt1.value.as_channel_id() {
                                                Some(log_ch)
                                            } else {
                                                respond_ephemeral_embed(
                                                    ctx,
                                                    command,
                                                    tr(lng, "TRAP_LOG_INVALID"),
                                                )
                                                .await;
                                                return;
                                            }
                                        } else {
                                            None
                                        };

                                    if let Some(bot_perms) = command.app_permissions {
                                        if bot_perms.ban_members() {
                                            if let Some(log_ch) = log_channel {
                                                let can_send_log = match ctx
                                                    .http
                                                    .get_channel(log_ch)
                                                    .await
                                                {
                                                    Ok(log_ch) => match log_ch {
                                                        Channel::Guild(ch) => {
                                                            if ch.guild_id == guild_id {
                                                                if ch.kind == ChannelType::Text {
                                                                    match ctx
                                                                        .http
                                                                        .get_guild(guild_id)
                                                                        .await
                                                                    {
                                                                        Ok(guild) => {
                                                                            match ctx.http.get_member(guild_id, BOT_USERID).await {
                                                                                Ok(bot) => {
                                                                                    if guild.user_permissions_in(&ch, &bot).send_messages() {
                                                                                        None
                                                                                    } else {
                                                                                        Some(tr(lng, "TRAP_LOG_SEND_PERMISSION"))
                                                                                    }
                                                                                }
                                                                                Err(e) => {
                                                                                    eprintln!("[ERROR] Command get_member(): {:?}", e);
                                                                                    Some(tr(lng, "COMMON_MEMBER_FETCH_FAILED"))
                                                                                }
                                                                            }
                                                                        }
                                                                        Err(e) => {
                                                                            eprintln!("[ERROR] Command get_guild(): {:?}", e);
                                                                            Some(tr(lng, "COMMON_GUILD_FETCH_FAILED"))
                                                                        }
                                                                    }
                                                                } else {
                                                                    Some(tr(
                                                                        lng,
                                                                        "TRAP_LOG_NOT_TEXT",
                                                                    ))
                                                                }
                                                            } else {
                                                                Some(tr(
                                                                    lng,
                                                                    "TRAP_LOG_OTHER_GUILD",
                                                                ))
                                                            }
                                                        }
                                                        _ => Some(tr(lng, "TRAP_LOG_NOT_GUILD")),
                                                    },
                                                    Err(e) => {
                                                        eprintln!(
                                                            "[ERROR] Command get_channel(): {:?}",
                                                            e
                                                        );
                                                        Some(tr(lng, "TRAP_LOG_MISSING"))
                                                    }
                                                };
                                                if let Some(log) = can_send_log {
                                                    if let Err(e) = command
                                                        .create_response(
                                                            &ctx.http,
                                                            CreateInteractionResponse::Message(
                                                                CreateInteractionResponseMessage::new()
                                                                    .embed(
                                                                        CreateEmbed::new()
                                                                            .description(log)
                                                                            .color(0xFFAAAA),
                                                                    )
                                                                    .allowed_mentions(
                                                                        CreateAllowedMentions::new().empty_users(),
                                                                    )
                                                                    .ephemeral(true),
                                                            ),
                                                        )
                                                        .await
                                                    {
                                                        eprintln!("[ERROR] Command create_response(): {:?}", e);
                                                    }
                                                    return;
                                                }
                                            }

                                            let exists = {
                                                let lock = trap_ids.lock().await;
                                                lock.contains_key(&guild_id.get())
                                            };

                                            if !exists {
                                                let trap_info = (
                                                    guild_id.get(),
                                                    trigger_channel.get(),
                                                    log_channel.map(|c| c.get()),
                                                );
                                                match sqlx::query(
                                                    "INSERT INTO trap (guild_id, channel_id, log_id) VALUES (?, ?, ?)",
                                                )
                                                .bind(trap_info.0)
                                                .bind(trap_info.1)
                                                .bind(trap_info.2)
                                                .execute(pool)
                                                .await
                                                {
                                                    Ok(_) => {
                                                        {
                                                            let mut lock = trap_ids.lock().await;
                                                            lock.insert(
                                                                trap_info.0,
                                                                (trap_info.1, trap_info.2),
                                                            );
                                                        }
                                                        respstr = tr(lng, "TRAP_SET");
                                                    }
                                                    Err(e) => {
                                                        eprintln!("[ERROR] Command sqlx::query(): {:?}", e);
                                                        respstr = tr(lng, "ERROR_DB_SAVE");
                                                    }
                                                }
                                            } else {
                                                respstr = tr(lng, "TRAP_ALREADY");
                                            }
                                        } else {
                                            respstr = tr(lng, "TRAP_BAN_PERMISSION");
                                        }
                                    } else {
                                        respstr = tr(lng, "COMMON_BOT_PERMISSION_CHECK_FAILED");
                                    }
                                } else {
                                    respstr = tr(lng, "TRAP_TRIGGER_NOT_TEXT");
                                }
                            } else {
                                respstr = tr(lng, "TRAP_TRIGGER_OTHER_GUILD");
                            }
                        }
                        _ => {
                            respstr = tr(lng, "TRAP_TRIGGER_NOT_GUILD");
                        }
                    },
                    Err(e) => {
                        eprintln!("[ERROR] Command get_channel(): {:?}", e);
                        respstr = tr(lng, "TRAP_TRIGGER_MISSING");
                    }
                }
            } else {
                respstr = tr(lng, "TRAP_TRIGGER_INVALID");
            }
        } else {
            respstr = tr(lng, "TRAP_TRIGGER_EMPTY");
        }
    } else {
        respstr = tr(lng, "COMMON_GUILD_ONLY");
    }

    if let Err(e) = command
        .create_response(
            &ctx.http,
            CreateInteractionResponse::Message(
                CreateInteractionResponseMessage::new()
                    .embed(CreateEmbed::new().description(respstr).color(0xFFAAAA))
                    .allowed_mentions(CreateAllowedMentions::new().empty_users())
                    .ephemeral(true),
            ),
        )
        .await
    {
        eprintln!("[ERROR] Command create_response(): {:?}", e);
    }
}

pub async fn handle_trap_remove(
    ctx: &Context,
    command: &CommandInteraction,
    trap_ids: &TrapIdsStore,
    pool: &MySqlPool,
    lng: Lang,
) {
    let respstr;
    if let Some(guild_id) = command.guild_id {
        let guild_id_raw = guild_id.get();
        let exists = {
            let lock = trap_ids.lock().await;
            lock.contains_key(&guild_id_raw)
        };

        if exists {
            match sqlx::query("DELETE FROM trap WHERE guild_id = ?")
                .bind(guild_id_raw)
                .execute(pool)
                .await
            {
                Ok(_) => {
                    {
                        let mut lock = trap_ids.lock().await;
                        lock.remove(&guild_id_raw);
                    }
                    respstr = tr(lng, "TRAP_DELETED");
                }
                Err(e) => {
                    eprintln!("[ERROR] Command sqlx::query(): {:?}", e);
                    respstr = tr(lng, "ERROR_DB_DELETE");
                }
            }
        } else {
            respstr = tr(lng, "TRAP_NONE");
        }
    } else {
        respstr = tr(lng, "COMMON_GUILD_ONLY");
    }

    respond_ephemeral_embed(ctx, command, respstr).await;
}
