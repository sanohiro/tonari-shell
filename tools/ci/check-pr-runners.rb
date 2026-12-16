# PR jobs use explicit Linux runners. Keep release-only jobs behind a
# positive event gate so a new PR trigger cannot accidentally schedule them.
require 'yaml'

Dir.glob('.github/workflows/*.{yaml,yml}').each do |path|
  workflow = YAML.safe_load(File.read(path), aliases: true)
  # YAML 1.1 also parses the key "on" as true.
  events = workflow.fetch('on') { workflow[true] }
  names = events.is_a?(Hash) ? events.keys : Array(events)
  next unless names.any? { |event| event.to_s.start_with?('pull_request') }

  workflow.fetch('jobs').each do |name, job|
    next if job['runs-on'].to_s.match?(/\Aubuntu-(?:latest|\d{2}\.\d{2})(?:-arm)?\z/)
    next if job['if'] == "github.ref_type == 'tag' && (github.event_name == 'push' || github.event_name == 'workflow_dispatch')"

    abort "#{path} / #{name} must use an explicit Linux runner for pull requests"
  end
end
