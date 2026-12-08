use serenity::all::{
    CommandInteraction, CreateEmbed, CreateInteractionResponse, CreateInteractionResponseMessage,
};
use serenity::prelude::Context;

use crate::utils::{tr, Lang};

pub async fn handle_inquiry(ctx: &Context, command: &CommandInteraction, lng: Lang) {
    if let Err(e) = command
        .create_response(
            &ctx.http,
            CreateInteractionResponse::Message(
                CreateInteractionResponseMessage::new()
                    .embed(
                        CreateEmbed::new()
                            .title(tr(lng, "INQUIRY_DM_TITLE"))
                            .description(tr(lng, "INQUIRY_DM"))
                            .color(0xFFAAAA),
                    )
                    .ephemeral(true),
            ),
        )
        .await
    {
        eprintln!("[ERROR] Command create_response(): {:?}", e);
    }
}
