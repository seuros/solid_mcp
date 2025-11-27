# frozen_string_literal: true

module SolidMCP
  class Engine < ::Rails::Engine
    isolate_namespace SolidMCP

    config.solid_mcp = ActiveSupport::OrderedOptions.new

    config.generators do |g|
      g.test_framework :minitest
    end

    # Ensure app/models is in the autoload paths
    config.autoload_paths << root.join("app/models")

    # Don't automatically add migrations - use the generator instead
    # initializer "solid_mcp.migrations" do
    #   config.paths["db/migrate"].expanded.each do |expanded_path|
    #     Rails.application.config.paths["db/migrate"] << expanded_path
    #   end
    # end

    initializer "solid_mcp.configuration" do
      # Set default configuration if not already configured
      SolidMCP.configuration ||= Configuration.new

      config.solid_mcp.each do |name, value|
        SolidMCP.configuration.public_send("#{name}=", value)
      end
    end

    initializer "solid_mcp.start_message_writer" do
      # Start the message writer in non-test environments
      unless Rails.env.test?
        Rails.application.config.to_prepare do
          SolidMCP::MessageWriter.instance
        end
      end
    end
  end
end
