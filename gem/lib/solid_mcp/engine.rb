# frozen_string_literal: true

require "rails/engine"

module SolidMCP
  # Mounts the RPC endpoint; never starts the edge, which runs as its own process.
  class Engine < ::Rails::Engine
    isolate_namespace SolidMCP

    config.solid_mcp = ActiveSupport::OrderedOptions.new

    initializer "solid_mcp.configuration", before: :load_config_initializers do |app|
      SolidMCP.config.assign(app.config.solid_mcp.to_h)
    end

    # Block this path at the public proxy as well: it acts for every user.
    initializer "solid_mcp.rpc_endpoint", after: :load_config_initializers do |app|
      next if SolidMCP.config.rpc_token.to_s.empty?

      require "solid_mcp/rpc_endpoint"
      mount_path = SolidMCP.config.mount_path
      app.routes.append { mount SolidMCP::RpcEndpoint.new, at: mount_path, as: :solid_mcp_rpc }
    end
  end
end
