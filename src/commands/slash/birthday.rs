use chrono::{Duration, Local, Timelike, Utc};
use serenity::all::{
    ButtonStyle, CommandInteraction, ComponentInteraction, CreateButton, CreateEmbed,
    CreateInteractionResponse, CreateInteractionResponseFollowup, CreateInteractionResponseMessage,
};
use serenity::prelude::Context;
use sqlx::MySqlPool;

use crate::db::get_row_datetime;
use crate::utils::{tr, Lang};

pub async fn handle_birthday(
    ctx: &Context,
    command: &CommandInteraction,
    pool: &MySqlPool,
    lng: Lang,
) {
    let now = Local::now().time();
    if (now.hour() == 23 && now.minute() >= 59) || (now.hour() == 0 && now.minute() == 0) {
        if let Err(e) = command
            .create_response(
                &ctx.http,
                CreateInteractionResponse::Message(
                    CreateInteractionResponseMessage::new()
                        .content(tr(lng, "BIRTHDAY_MAINTENANCE"))
                        .ephemeral(true),
                ),
            )
            .await
        {
            eprintln!("[ERROR] Command create_response(): {:?}", e);
        }
    }
    if let Err(e) = command.defer_ephemeral(&ctx.http).await {
        eprintln!("[ERROR] Command defer(): {:?}", e);
        return;
    }

    let respstr;
    let user_id = command.user.id.get();

    if let Some(opt) = command.data.options.first() {
        if let Some(mmdd) = opt.value.as_i64() {
            let row_opt = sqlx::query("SELECT data, time FROM birthday_user WHERE id = ?")
                .bind(user_id)
                .fetch_optional(pool)
                .await
                .unwrap_or(None);

            let is_okuser = if let Some(record) = row_opt {
                let time_opt = get_row_datetime(&record, "time");
                if let Some(t) = time_opt {
                    if t < (Utc::now() - Duration::days(364)) {
                        1
                    } else {
                        2
                    }
                } else {
                    1
                }
            } else {
                0
            };

            if is_okuser > 1 {
                respstr = tr(lng, "BIRTHDAY_ONCE_A_YEAR");
            } else {
                let month = (mmdd / 100) as u32;
                let day = (mmdd % 100) as u32;

                let is_wrong_month = !(1..=12).contains(&month);
                let is_wrong_day = !(1..=31).contains(&day);

                if is_wrong_month && is_wrong_day {
                    respstr = tr(lng, "BIRTHDAY_INVALID_DATE");
                } else if is_wrong_day {
                    respstr = tr(lng, "BIRTHDAY_INVALID_DAY");
                } else if is_wrong_month {
                    respstr = tr(lng, "BIRTHDAY_INVALID_MONTH");
                } else if month == 2 && day > 29 {
                    respstr = tr(lng, "BIRTHDAY_FEB_MAX_DAYS");
                } else if month == 2 && day == 29 {
                    let suffix = if is_okuser == 1 { "_update" } else { "" };
                    let bt1 = CreateButton::new(format!(
                        "birthday_leap_forward{}:{}",
                        suffix,
                        command.user.id.get()
                    ))
                    .label("2/28")
                    .style(ButtonStyle::Primary);
                    let bt2 = CreateButton::new(format!(
                        "birthday_leap_keep{}:{}",
                        suffix,
                        command.user.id.get()
                    ))
                    .label(tr(lng, "BIRTHDAY_KEEP"))
                    .style(ButtonStyle::Secondary);
                    let bt3 = CreateButton::new(format!(
                        "birthday_leap_backward{}:{}",
                        suffix,
                        command.user.id.get()
                    ))
                    .label("3/1")
                    .style(ButtonStyle::Primary);
                    let embed = CreateEmbed::new()
                        .title(tr(lng, "BIRTHDAY_FEB29"))
                        .color(0xFFAAAA)
                        .description(tr(lng, "BIRTHDAY_LEAP_PROMPT"));
                    if let Err(e) = command
                        .create_followup(
                            &ctx.http,
                            CreateInteractionResponseFollowup::new()
                                .add_embed(embed)
                                .button(bt1)
                                .button(bt2)
                                .button(bt3),
                        )
                        .await
                    {
                        eprintln!("[ERROR] birthday_set create_followup(): {:?}", e);
                    }
                    return;
                } else {
                    let mmdd_num = format!("{:02}{:02}", month, day).parse::<u16>().unwrap();

                    if is_okuser == 1 {
                        sqlx::query("UPDATE birthday_user SET data = ? WHERE id = ?")
                            .bind(mmdd_num)
                            .bind(user_id)
                            .execute(pool)
                            .await
                            .unwrap();

                        respstr = tr(lng, "BIRTHDAY_UPDATED");
                    } else {
                        sqlx::query("INSERT INTO birthday_user (id, data) VALUES (?, ?)")
                            .bind(user_id)
                            .bind(mmdd_num)
                            .execute(pool)
                            .await
                            .unwrap();

                        respstr = tr(lng, "BIRTHDAY_SET");
                    }
                }
            }
        } else {
            respstr = tr(lng, "BIRTHDAY_INVALID_VALUE");
        }
    } else {
        let record_opt = sqlx::query("SELECT time, unused FROM birthday_user WHERE id = ?")
            .bind(user_id)
            .fetch_optional(pool)
            .await
            .unwrap_or(None);

        if let Some(record) = record_opt {
            let time_opt = get_row_datetime(&record, "time");
            let is_old = time_opt
                .map(|t| t < (Utc::now() - Duration::days(364)))
                .unwrap_or(true);

            if is_old {
                sqlx::query("DELETE FROM birthday_user WHERE id = ?")
                    .bind(user_id)
                    .execute(pool)
                    .await
                    .unwrap();
                respstr = tr(lng, "BIRTHDAY_REMOVED");
            } else {
                sqlx::query("UPDATE birthday_user SET unused = true WHERE id = ?")
                    .bind(user_id)
                    .execute(pool)
                    .await
                    .unwrap();
                respstr = tr(lng, "BIRTHDAY_REMOVED");
            }
        } else {
            respstr = tr(lng, "BIRTHDAY_USER_NOT_FOUND");
        }
    }

    if let Err(e) = command
        .create_followup(
            &ctx.http,
            CreateInteractionResponseFollowup::new().content(respstr),
        )
        .await
    {
        eprintln!(
            "[ERROR] Command create_followup() at line {}: {:?}",
            line!(),
            e
        );
    }
}

pub async fn handle_birthday_button(
    ctx: &Context,
    component: &ComponentInteraction,
    pool: &MySqlPool,
    custom_id_prefix: &str,
    lng: Lang,
) {
    let user_id = component.user.id.get();
    let mmdd: u16 = if custom_id_prefix == "birthday_leap_forward"
        || custom_id_prefix == "birthday_leap_forward_update"
    {
        228
    } else if custom_id_prefix == "birthday_leap_keep"
        || custom_id_prefix == "birthday_leap_keep_update"
    {
        229
    } else {
        301
    };

    let message = if custom_id_prefix.ends_with("_update") {
        tr(lng, "BIRTHDAY_UPDATED")
    } else {
        tr(lng, "BIRTHDAY_SET")
    };

    if custom_id_prefix.ends_with("_update") {
        sqlx::query("UPDATE birthday_user SET data = ? WHERE id = ?")
            .bind(mmdd)
            .bind(user_id)
            .execute(pool)
            .await
            .unwrap();
    } else {
        sqlx::query(
            "INSERT INTO birthday_user (id, data) VALUES (?, ?) ON DUPLICATE KEY UPDATE data = ?",
        )
        .bind(user_id)
        .bind(mmdd)
        .bind(mmdd)
        .execute(pool)
        .await
        .unwrap();
    }

    let embed = CreateEmbed::new().title(message).color(0x00FF00);

    if let Err(e) = component
        .create_response(
            &ctx.http,
            CreateInteractionResponse::UpdateMessage(
                CreateInteractionResponseMessage::new()
                    .embed(embed)
                    .components(vec![]),
            ),
        )
        .await
    {
        eprintln!("[ERROR] Button birthday_leap_: {:?}", e);
    }
}
