#![cfg(feature = "text-to-motion")]

use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
use crate::ecs::resource::GrpcServerProcess;
use crate::ecs::world::World;
use thyllore_vulkan_core::resource::GraphicsResources;

#[derive(Clone, Copy, Debug, thyllore_history_core::EditLabel)]
pub enum GrpcServerEvent {
    #[edit_label("Start gRPC server")]
    Start,
    #[edit_label("Stop gRPC server")]
    Stop,
}

impl UiCommand for GrpcServerEvent {
    fn apply(self: Box<Self>, world: &mut World, _: &mut AssetStorage, _: &GraphicsResources) {
        let Some(mut server) = world.get_resource_mut::<GrpcServerProcess>() else {
            return;
        };

        match *self {
            GrpcServerEvent::Start => start_grpc_server(&mut server),
            GrpcServerEvent::Stop => server.stop(),
        }
    }
}

fn start_grpc_server(server: &mut GrpcServerProcess) {
    if let Err(error) = server.start() {
        log_error!("Failed to start gRPC server: {}", error);
        server.last_error = Some(error);
    }
}

fn finish_server_stop(world: &mut World, _: &mut AssetStorage) {
    if let Some(mut server) = world.get_resource_mut::<GrpcServerProcess>() {
        server.finish_stop();
    }
}

crate::dispatch_prep_hook!("grpc_server_stop", finish_server_stop);
