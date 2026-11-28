#![allow(non_snake_case)]

use std::fs;
use std::path::Path;

use macroquad::prelude::{Color, DrawTextureParams, FilterMode, Texture2D, draw_texture_ex, vec2};
use serde_json::Value;

use crate::backend::mod_support;
use crate::objects::game_camera::GameCamera;

struct StageLayer {
    texture: Texture2D,
    position: macroquad::math::Vec2,
    scroll_factor: macroquad::math::Vec2,
    scale: f32,
    flip_x: bool,
}

pub struct StageWorld {
    pub stage_name: String,
    background: Vec<StageLayer>,
    foreground: Vec<StageLayer>,
    pixel_stage: bool,
    mod_folder: Option<String>,
}

impl StageWorld {
    pub async fn load(stage_name: &str, antialiasing: bool) -> Self {
        Self::load_from_mod(stage_name, antialiasing, None).await
    }

    pub async fn load_from_mod(
        stage_name: &str,
        antialiasing: bool,
        mod_folder: Option<&str>,
    ) -> Self {
        let stage_json = mod_support::resolve_asset_path_from_mod(
            Path::new("assets/stages").join(format!("{stage_name}.json")),
            mod_folder,
        );
        let directory = fs::read_to_string(stage_json)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|json| json["directory"].as_str().map(str::to_string))
            .unwrap_or_else(|| "week1".to_string());
        let pixel_stage = stage_name == "school" || stage_name == "schoolEvil";

        let mut world = Self {
            stage_name: stage_name.to_string(),
            background: Vec::new(),
            foreground: Vec::new(),
            pixel_stage,
            mod_folder: mod_folder.map(str::to_string),
        };

        // A custom Psych stage with an explicitly empty directory supplies its
        // own scene through stages/<name>.lua. Do not inject the generic
        // stageback/stagefront fallback underneath those Lua sprites.
        if directory.trim().is_empty()
            && mod_support::resolve_stage_script_path_from_mod(stage_name, mod_folder).is_some()
        {
            return world;
        }

        match stage_name {
            "stage" => {
                world
                    .add(
                        &directory,
                        "stageback",
                        -600.0,
                        -200.0,
                        0.9,
                        0.9,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "stagefront",
                        -650.0,
                        600.0,
                        0.9,
                        0.9,
                        1.1,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "stage_light",
                        -125.0,
                        -100.0,
                        0.9,
                        0.9,
                        1.1,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "stage_light",
                        1225.0,
                        -100.0,
                        0.9,
                        0.9,
                        1.1,
                        true,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "stagecurtains",
                        -500.0,
                        -300.0,
                        1.3,
                        1.3,
                        1.17,
                        false,
                        antialiasing,
                    )
                    .await;
            }
            "spooky" => {
                world
                    .add(
                        &directory,
                        "halloween_bg",
                        -200.0,
                        -100.0,
                        1.0,
                        1.0,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
            }
            "philly" => {
                world
                    .add(
                        &directory,
                        "philly/sky",
                        -100.0,
                        0.0,
                        0.1,
                        0.1,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "philly/city",
                        -10.0,
                        0.0,
                        0.3,
                        0.3,
                        0.85,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "philly/window",
                        -10.0,
                        0.0,
                        0.3,
                        0.3,
                        0.85,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "philly/behindTrain",
                        -40.0,
                        50.0,
                        1.0,
                        1.0,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "philly/street",
                        -40.0,
                        50.0,
                        1.0,
                        1.0,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
            }
            "phillyBlazin" => {
                world
                    .add(
                        &directory,
                        "phillyBlazin/skyBlur",
                        -500.0,
                        -120.0,
                        0.0,
                        0.0,
                        1.75,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "phillyBlazin/streetBlur",
                        -600.0,
                        -175.0,
                        0.0,
                        0.0,
                        1.75,
                        false,
                        antialiasing,
                    )
                    .await;
            }
            "phillyStreets" => {
                world
                    .add(
                        &directory,
                        "phillyStreets/phillySkybox",
                        -650.0,
                        -375.0,
                        0.1,
                        0.1,
                        0.65,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "phillyStreets/phillySkyline",
                        -545.0,
                        -273.0,
                        0.2,
                        0.2,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "phillyStreets/phillyForegroundCity",
                        625.0,
                        94.0,
                        0.3,
                        0.3,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "phillyStreets/phillyConstruction",
                        1800.0,
                        364.0,
                        0.7,
                        1.0,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "phillyStreets/phillyHighwayLights",
                        284.0,
                        305.0,
                        1.0,
                        1.0,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "phillyStreets/phillyHighway",
                        139.0,
                        209.0,
                        1.0,
                        1.0,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "phillyStreets/phillySmog",
                        -6.0,
                        245.0,
                        0.8,
                        1.0,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "phillyStreets/phillyForeground",
                        88.0,
                        317.0,
                        1.0,
                        1.0,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
            }
            "limo" => {
                world
                    .add(
                        &directory,
                        "limo/limoSunset",
                        -120.0,
                        -50.0,
                        0.1,
                        0.1,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "limo/bgLimo",
                        -150.0,
                        480.0,
                        0.4,
                        0.4,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "limo/limoDrive",
                        -120.0,
                        550.0,
                        1.0,
                        1.0,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
            }
            "mall" => {
                world
                    .add(
                        &directory,
                        "christmas/bgWalls",
                        -1000.0,
                        -500.0,
                        0.2,
                        0.2,
                        0.8,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "christmas/upperBop",
                        -240.0,
                        -90.0,
                        0.33,
                        0.33,
                        0.85,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "christmas/bgEscalator",
                        -1100.0,
                        -600.0,
                        0.3,
                        0.3,
                        0.9,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "christmas/christmasTree",
                        370.0,
                        -250.0,
                        0.4,
                        0.4,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "christmas/fgSnow",
                        -600.0,
                        700.0,
                        1.0,
                        1.0,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
            }
            "mallEvil" => {
                world
                    .add(
                        &directory,
                        "christmas/evilBG",
                        -400.0,
                        -500.0,
                        0.2,
                        0.2,
                        0.8,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "christmas/evilTree",
                        300.0,
                        -300.0,
                        0.2,
                        0.2,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "christmas/evilSnow",
                        -200.0,
                        700.0,
                        1.0,
                        1.0,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
            }
            "school" => {
                world
                    .add(
                        &directory,
                        "weeb/weebSky",
                        0.0,
                        0.0,
                        0.1,
                        0.1,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "weeb/weebSchool",
                        -200.0,
                        0.0,
                        0.6,
                        0.9,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "weeb/weebStreet",
                        -200.0,
                        0.0,
                        0.95,
                        0.95,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "weeb/weebTreesBack",
                        -30.0,
                        130.0,
                        0.9,
                        0.9,
                        0.8,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "weeb/bgFreaks",
                        -100.0,
                        190.0,
                        0.9,
                        0.9,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
            }
            "schoolEvil" => {
                world
                    .add(
                        &directory,
                        "weeb/animatedEvilSchool_low",
                        -200.0,
                        -100.0,
                        0.8,
                        0.9,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "weeb/bgGhouls",
                        -100.0,
                        190.0,
                        0.9,
                        0.9,
                        6.0,
                        false,
                        antialiasing,
                    )
                    .await;
            }
            "tank" => {
                world
                    .add(
                        &directory,
                        "tankSky",
                        -400.0,
                        -400.0,
                        0.0,
                        0.0,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "tankClouds",
                        -400.0,
                        -20.0,
                        0.1,
                        0.1,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "tankMountains",
                        -300.0,
                        -20.0,
                        0.2,
                        0.2,
                        1.2,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "tankBuildings",
                        -200.0,
                        0.0,
                        0.3,
                        0.3,
                        1.1,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "tankRuins",
                        -200.0,
                        0.0,
                        0.35,
                        0.35,
                        1.1,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "tankWatchtower",
                        100.0,
                        50.0,
                        0.5,
                        0.5,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "tankGround",
                        -420.0,
                        -150.0,
                        1.0,
                        1.0,
                        1.15,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add_foreground(
                        &directory,
                        "tank0",
                        -500.0,
                        650.0,
                        1.7,
                        1.5,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add_foreground(
                        &directory,
                        "tank2",
                        450.0,
                        940.0,
                        1.5,
                        1.5,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add_foreground(
                        &directory,
                        "tank5",
                        1620.0,
                        700.0,
                        1.5,
                        1.5,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
            }
            _ => {
                world
                    .add(
                        &directory,
                        "stageback",
                        -600.0,
                        -200.0,
                        0.9,
                        0.9,
                        1.0,
                        false,
                        antialiasing,
                    )
                    .await;
                world
                    .add(
                        &directory,
                        "stagefront",
                        -650.0,
                        600.0,
                        0.9,
                        0.9,
                        1.1,
                        false,
                        antialiasing,
                    )
                    .await;
            }
        }

        // Pixel stages must retain sharp nearest-neighbour sampling.
        if pixel_stage {
            for layer in world.background.iter().chain(world.foreground.iter()) {
                layer.texture.set_filter(FilterMode::Nearest);
            }
        }
        world
    }

    async fn add(
        &mut self,
        directory: &str,
        asset: &str,
        x: f32,
        y: f32,
        scroll_x: f32,
        scroll_y: f32,
        scale: f32,
        flip_x: bool,
        antialiasing: bool,
    ) {
        self.add_to(
            false,
            directory,
            asset,
            x,
            y,
            scroll_x,
            scroll_y,
            scale,
            flip_x,
            antialiasing,
        )
        .await;
    }

    async fn add_foreground(
        &mut self,
        directory: &str,
        asset: &str,
        x: f32,
        y: f32,
        scroll_x: f32,
        scroll_y: f32,
        scale: f32,
        flip_x: bool,
        antialiasing: bool,
    ) {
        self.add_to(
            true,
            directory,
            asset,
            x,
            y,
            scroll_x,
            scroll_y,
            scale,
            flip_x,
            antialiasing,
        )
        .await;
    }

    async fn add_to(
        &mut self,
        foreground: bool,
        directory: &str,
        asset: &str,
        x: f32,
        y: f32,
        scroll_x: f32,
        scroll_y: f32,
        scale: f32,
        flip_x: bool,
        antialiasing: bool,
    ) {
        let path = mod_support::resolve_asset_path_from_mod(
            Path::new("assets/images/stages")
                .join(directory)
                .join(format!("{asset}.png")),
            self.mod_folder.as_deref(),
        );
        let Some(path_text) = path.to_str() else {
            return;
        };
        let Ok(texture) = mod_support::load_texture(path_text).await else {
            return;
        };
        texture.set_filter(if self.pixel_stage || !antialiasing {
            FilterMode::Nearest
        } else {
            FilterMode::Linear
        });

        let layer = StageLayer {
            texture,
            position: vec2(x, y),
            scroll_factor: vec2(scroll_x, scroll_y),
            scale,
            flip_x,
        };
        if foreground {
            self.foreground.push(layer);
        } else {
            self.background.push(layer);
        }
    }

    pub fn draw_background(&self, camera: &GameCamera) {
        for layer in &self.background {
            draw_layer(layer, camera);
        }
    }

    pub fn draw_foreground(&self, camera: &GameCamera) {
        for layer in &self.foreground {
            draw_layer(layer, camera);
        }
    }

    pub fn loaded_layers(&self) -> usize {
        self.background.len() + self.foreground.len()
    }
}

fn draw_layer(layer: &StageLayer, camera: &GameCamera) {
    let x = layer.position.x + camera.scroll.x * (1.0 - layer.scroll_factor.x);
    let y = layer.position.y + camera.scroll.y * (1.0 - layer.scroll_factor.y);
    draw_texture_ex(
        &layer.texture,
        x,
        y,
        Color::new(1.0, 1.0, 1.0, 1.0),
        DrawTextureParams {
            dest_size: Some(vec2(
                layer.texture.width() * layer.scale,
                layer.texture.height() * layer.scale,
            )),
            flip_x: layer.flip_x,
            ..Default::default()
        },
    );
}
