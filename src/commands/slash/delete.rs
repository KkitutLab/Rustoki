use chrono::Local;
use serenity::all::{
    ChannelId, CommandInteraction, CreateAllowedMentions, CreateEmbed, EditInteractionResponse,
    GetMessages, MessageId, Permissions,
};
use serenity::prelude::Context;
use std::sync::Arc;
use tokio::sync::Mutex;

use crate::constants::GUILD_ID;
use crate::utils::{tr, tr_args, Lang};

pub type DeleteMessagesStore = Arc<
    Mutex<
        Vec<(
            u64,
            (u64, u64, u64),
            (u64, u64, u64),
            chrono::DateTime<Local>,
        )>,
    >,
>;

pub async fn handle_delete_select(
    ctx: &Context,
    command: &CommandInteraction,
    delete_messages: &DeleteMessagesStore,
    dm_channels: &Arc<Mutex<Vec<(u64, u64)>>>,
    is_first: bool,
    lng: Lang,
) {
    if let Err(e) = command.defer_ephemeral(&ctx.http).await {
        eprintln!("[ERROR] Command defer(): {:?}", e);
        return;
    }

    let respstr;
    let user_id = command.user.id.get();

    if let Some(message_id) = command.data.target_id {
        if let Some(guild_id) = command.guild_id {
            if let Some(ref member) = command.member {
                let perms = member.permissions.unwrap_or(Permissions::empty());
                if perms.manage_messages() {
                    let channel_id = command.channel_id;

                    let in_admin_dm = guild_id.get() == GUILD_ID.get() && {
                        let guard = dm_channels.lock().await;
                        guard.iter().any(|&(ch, _)| ch == channel_id.get())
                    };

                    if !in_admin_dm {
                        let id = message_id.get();
                        let mut duplicate = false;

                        {
                            let mut lock = delete_messages.lock().await;

                            if let Some(entry) =
                                lock.iter_mut().find(|(uid, _, _, _)| *uid == user_id)
                            {
                                let other_id = if is_first { entry.2 .0 } else { entry.1 .0 };
                                if other_id == id {
                                    duplicate = true;
                                } else {
                                    let slot = if is_first { &mut entry.1 } else { &mut entry.2 };
                                    slot.0 = id;
                                    slot.1 = guild_id.get();
                                    slot.2 = channel_id.get();
                                    entry.3 = Local::now();
                                }
                            } else {
                                let current_target = (id, guild_id.get(), channel_id.get());
                                let empty_target = (0, 0, 0);
                                if is_first {
                                    lock.push((
                                        user_id,
                                        current_target,
                                        empty_target,
                                        Local::now(),
                                    ));
                                } else {
                                    lock.push((
                                        user_id,
                                        empty_target,
                                        current_target,
                                        Local::now(),
                                    ));
                                }
                            }
                        }

                        if duplicate {
                            respstr = tr(lng, "DELETE_DUPLICATE").to_string();
                        } else {
                            respstr = format!(
                                "{}\nID: {}",
                                if is_first {
                                    tr(lng, "DELETE_FIRST_SELECTED")
                                } else {
                                    tr(lng, "DELETE_END_SELECTED")
                                },
                                message_id.to_message_id().link(channel_id, Some(guild_id))
                            );
                        }
                    } else {
                        respstr = tr(lng, "DELETE_ADMIN_DM").to_string();
                    }
                } else {
                    respstr = tr(lng, "DELETE_USER_PERMISSION").to_string();
                }
            } else {
                respstr = tr(lng, "COMMON_MEMBER_INFO_FAILED").to_string();
            }
        } else {
            respstr = tr(lng, "COMMON_GUILD_ONLY_SHORT").to_string();
        }
    } else {
        respstr = tr(lng, "COMMON_MESSAGE_ID_FAILED").to_string();
    }

    edit_ephemeral_embed(ctx, command, &respstr).await;
}

pub async fn edit_ephemeral_embed(ctx: &Context, command: &CommandInteraction, description: &str) {
    if let Err(e) = command
        .edit_response(
            &ctx.http,
            EditInteractionResponse::new()
                .embed(CreateEmbed::new().description(description).color(0xFFAAAA))
                .allowed_mentions(CreateAllowedMentions::new().empty_users()),
        )
        .await
    {
        eprintln!("[ERROR] Command edit_response(): {:?}", e);
    }
}

pub async fn handle_delete_run(
    ctx: &Context,
    command: &CommandInteraction,
    delete_messages: &DeleteMessagesStore,
    lng: Lang,
) {
    if let Err(e) = command.defer_ephemeral(&ctx.http).await {
        eprintln!("[ERROR] Command defer(): {:?}", e);
        return;
    }

    let respstr;

    if let Some(ref member) = command.member {
        let perms = member.permissions.unwrap_or(Permissions::empty());
        if perms.manage_messages() {
            if let Some(bot_perms) = command.app_permissions {
                if bot_perms.manage_messages() {
                    let user_id = command.user.id.get();
                    let entry_opt = {
                        let lock = delete_messages.lock().await;
                        lock.iter().find(|(uid, _, _, _)| *uid == user_id).cloned()
                    };

                    if let Some(entry) = entry_opt {
                        if entry.1 .0 == 0 {
                            respstr = tr(lng, "DELETE_FIRST_NOT_SELECTED").to_string();
                        } else if entry.2 .0 == 0 {
                            respstr = tr(lng, "DELETE_END_NOT_SELECTED").to_string();
                        } else if entry.1 .1 != entry.2 .1 {
                            respstr = tr(lng, "DELETE_DIFFERENT_GUILD").to_string();
                        } else if entry.1 .2 != entry.2 .2 {
                            respstr = tr(lng, "DELETE_DIFFERENT_CHANNEL").to_string();
                        } else {
                            let (start_id, end_id) = if entry.1 .0 < entry.2 .0 {
                                (entry.1 .0, entry.2 .0)
                            } else {
                                (entry.2 .0, entry.1 .0)
                            };
                            let channel_id = ChannelId::new(entry.1 .2);
                            let max_loops = 20;
                            let mut last_id = start_id;
                            let mut messages_to_delete: Vec<MessageId> = Vec::new();
                            let mut failed_error = None;

                            match channel_id.message(&ctx.http, start_id).await {
                                Ok(msg) => messages_to_delete.push(msg.id),
                                Err(e) => failed_error = Some(e),
                            }

                            let mut reached_max_loops = false;
                            if failed_error.is_none() {
                                for i in 0..max_loops {
                                    let messages = match channel_id
                                        .messages(
                                            &ctx.http,
                                            GetMessages::new().after(last_id).limit(50),
                                        )
                                        .await
                                    {
                                        Ok(msgs) => msgs,
                                        Err(e) => {
                                            failed_error = Some(e);
                                            break;
                                        }
                                    };

                                    if messages.is_empty() {
                                        break;
                                    }

                                    for message in &messages {
                                        let message_id = message.id.get();
                                        if message_id <= end_id {
                                            messages_to_delete.push(message.id);
                                        }
                                        if message_id > last_id {
                                            last_id = message_id;
                                        }
                                    }

                                    if last_id >= end_id {
                                        break;
                                    }

                                    if i + 1 == max_loops {
                                        reached_max_loops = true;
                                    }
                                }
                            }

                            if let Some(e) = failed_error {
                                respstr = format!("{}: {}", tr(lng, "DELETE_FETCH_FAILED"), e);
                            } else if messages_to_delete.is_empty() {
                                if reached_max_loops {
                                    respstr = tr(lng, "DELETE_TOO_MANY").to_string();
                                } else {
                                    respstr = tr(lng, "DELETE_NOTHING").to_string();
                                }
                            } else {
                                let mut delete_error = None;
                                for chunk in messages_to_delete.chunks(50) {
                                    if let Err(e) =
                                        channel_id.delete_messages(&ctx.http, chunk.iter()).await
                                    {
                                        delete_error = Some(format!(
                                            "{}: {}",
                                            tr(lng, "DELETE_DELETE_FAILED"),
                                            e
                                        ));
                                        break;
                                    }
                                }

                                if let Some(e) = delete_error {
                                    respstr = e;
                                } else {
                                    respstr = tr_args(
                                        lng,
                                        "COMMON_MESSAGES_DELETED",
                                        &[&messages_to_delete.len().to_string()],
                                    );
                                    let mut lock = delete_messages.lock().await;
                                    lock.retain(|(uid, _, _, _)| *uid != user_id);
                                }
                            }
                        }
                    } else {
                        respstr = tr(lng, "DELETE_NOT_SELECTED").to_string();
                    }
                } else {
                    respstr = tr(lng, "DELETE_BOT_PERMISSION").to_string();
                }
            } else {
                respstr = tr(lng, "COMMON_BOT_PERMISSION_CHECK_FAILED").to_string();
            }
        } else {
            respstr = tr(lng, "DELETE_USER_PERMISSION").to_string();
        }
    } else {
        respstr = tr(lng, "COMMON_MEMBER_INFO_FAILED").to_string();
    }

    edit_ephemeral_embed(ctx, command, &respstr).await;
}
